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
    autocomplete,
    grade::{find_deal_with_clock, grade_with_clock},
    hint::{hint_with_clock, hints_with_clock},
    microsoft_deal, presets,
    protocol::{
        format_step_json, parse_cards_json, parse_opts_json, presets_json, to_json, BestOut,
        SolveOut,
    },
    rules::migrate::migrate_v1_json,
    safe_steps,
    solver::{last_winnable_with_clock, maximize_with_clock, solve_with_clock},
    FindDealOptions, Game, GradeOptions, HintOptions, Rules, SolveOptions, State, Step,
};
use wasm_bindgen::prelude::*;

fn js_err(e: impl std::fmt::Display) -> JsError {
    JsError::new(&e.to_string())
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = Date, js_name = now)]
    fn date_now() -> f64;
}

#[cfg(target_arch = "wasm32")]
fn now_ms() -> u64 {
    date_now() as u64
}

#[cfg(not(target_arch = "wasm32"))]
fn now_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
}

/// Presets as JSON: `[{ "id": "klondike", "name": "Klondike" }, …]`.
#[wasm_bindgen]
pub fn presets() -> String {
    presets_json()
}

/// Format a single step JSON object as human-readable text (e.g. `"tableau 4 -> cell 1"`).
#[wasm_bindgen(js_name = formatStep)]
pub fn format_step(step_json: &str) -> Result<String, JsError> {
    format_step_json(step_json).map_err(js_err)
}

fn migrate_rules_impl(v1_json: &str) -> Result<String, String> {
    let v1: serde_json::Value = serde_json::from_str(v1_json).map_err(|e| e.to_string())?;
    let v2 = migrate_v1_json(&v1)?;
    serde_json::to_string_pretty(&v2).map_err(|e| e.to_string())
}

fn compile_rules_json(rules_json: &str) -> Result<Game, String> {
    let rules = Rules::from_json(rules_json).map_err(|e| e.to_string())?;
    Game::new(rules).map_err(|e| e.to_string())
}

fn compile_preset(id: &str) -> Result<Game, String> {
    let rules = presets::preset(id).ok_or_else(|| format!("no preset {id:?}"))?;
    Game::new(rules).map_err(|e| e.to_string())
}

fn compile_preset_with(id: &str, patch_json: &str) -> Result<Game, String> {
    let rules = presets::preset(id)
        .ok_or_else(|| format!("no preset {id:?}"))?
        .patch_json(patch_json)
        .map_err(|e| e.to_string())?;
    Game::new(rules).map_err(|e| e.to_string())
}

/// Migrate a v1 rules JSON document into v2 format (pretty-printed JSON, consistent with `rules()`).
#[wasm_bindgen(js_name = migrateRules)]
pub fn migrate_rules(v1_json: &str) -> Result<String, JsError> {
    migrate_rules_impl(v1_json).map_err(js_err)
}

/// One game's compiled rules. Create once, use for many positions.
#[wasm_bindgen]
pub struct Solver {
    game: Game,
}

#[wasm_bindgen]
impl Solver {
    /// From rules JSON.
    #[wasm_bindgen(constructor)]
    pub fn new(rules_json: &str) -> Result<Solver, JsError> {
        Ok(Solver {
            game: compile_rules_json(rules_json).map_err(js_err)?,
        })
    }

    /// From a preset id (see `presets()`).
    #[wasm_bindgen(js_name = fromPreset)]
    pub fn from_preset(id: &str) -> Result<Solver, JsError> {
        Ok(Solver {
            game: compile_preset(id).map_err(js_err)?,
        })
    }

    /// From a preset id with an RFC 7396 JSON Merge Patch applied to its rules.
    #[wasm_bindgen(js_name = fromPresetWith)]
    pub fn from_preset_with(id: &str, patch_json: &str) -> Result<Solver, JsError> {
        Ok(Solver {
            game: compile_preset_with(id, patch_json).map_err(js_err)?,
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
        let cards = parse_cards_json(cards_json).map_err(js_err)?;
        let s = self.game.deal_ordered(&cards).map_err(js_err)?;
        Ok(self.game.state_to_json(&s))
    }

    /// Validate a position JSON against this game's pack and pile capacities. Throws if invalid.
    pub fn validate(&self, state_json: &str) -> Result<(), JsError> {
        self.state(state_json)?;
        Ok(())
    }

    /// Solve a position. `options_json` is optional: `{ "max_states": 2000000, "timeout_ms": 1000,
    /// "strategy": "auto" | "depth_first" | "best_first", "autoplay": true }`.
    /// Returns `{ outcome, states, steps? }`.
    pub fn solve(&self, state_json: &str, options_json: Option<String>) -> Result<String, JsError> {
        let s = self.state(state_json)?;
        let opts: SolveOptions = parse_opts(options_json.as_deref())?;
        let r = solve_with_clock(&self.game, &s, &opts, None, Some(&now_ms));
        Ok(to_json(&SolveOut::from_result(&self.game, &s, &r, true)))
    }

    /// For games played for points: the line of play that ends with the most points.
    /// `options_json` as for `solve`. Returns `{ score, proven, states, steps }`.
    pub fn best(&self, state_json: &str, options_json: Option<String>) -> Result<String, JsError> {
        let s = self.state(state_json)?;
        let opts: SolveOptions = parse_opts(options_json.as_deref())?;
        let r = maximize_with_clock(&self.game, &s, &opts, None, Some(&now_ms));
        Ok(to_json(&BestOut::from_result(&self.game, &s, &r)))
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
        let opts: HintOptions = parse_opts(options_json.as_deref())?;
        Ok(to_json(&hint_with_clock(
            &self.game,
            &s,
            &opts,
            None,
            Some(&now_ms),
        )))
    }

    /// Ranked fair-hint recommendations (`{ candidates, samples, solved_samples,
    /// unsolvable_samples, gave_up_samples }`) without peeking at face-down cards.
    pub fn hints(&self, state_json: &str, options_json: Option<String>) -> Result<String, JsError> {
        let s = self.game.hint_state_from_json(state_json).map_err(js_err)?;
        let opts: HintOptions = parse_opts(options_json.as_deref())?;
        Ok(to_json(&hints_with_clock(
            &self.game,
            &s,
            &opts,
            None,
            Some(&now_ms),
        )))
    }

    /// Grade a single deal's solvability and difficulty (`{ status, difficulty?, ... }`).
    pub fn grade(&self, state_json: &str, options_json: Option<String>) -> Result<String, JsError> {
        let s = self.state(state_json)?;
        let opts: GradeOptions = parse_opts(options_json.as_deref())?;
        Ok(to_json(&grade_with_clock(
            &self.game,
            &s,
            &opts,
            None,
            Some(&now_ms),
        )))
    }

    /// Search sequentially for a solvable deal (optionally matching a target difficulty).
    /// Returns `{ seed, state, attempts, grade?, steps? }` or `null`.
    #[wasm_bindgen(js_name = findDeal)]
    pub fn find_deal(&self, options_json: Option<String>) -> Result<String, JsError> {
        let opts: FindDealOptions = parse_opts(options_json.as_deref())?;
        Ok(to_json(&find_deal_with_clock(
            &self.game,
            &opts,
            None,
            Some(&now_ms),
        )))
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
        let opts: SolveOptions = parse_opts(options_json.as_deref())?;
        let res = last_winnable_with_clock(&self.game, &s, &history, &opts, None, Some(&now_ms))
            .map_err(js_err)?;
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

fn parse_opts<T: serde::de::DeserializeOwned + Default>(json: Option<&str>) -> Result<T, JsError> {
    parse_opts_json(json).map_err(js_err)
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
        let empty: SolveOptions = parse_opts(Some("  ")).unwrap();
        assert_eq!(def.max_states, empty.max_states);
        let custom: SolveOptions = parse_opts(Some(r#"{"max_states":42}"#)).unwrap();
        assert_eq!(custom.max_states, 42);
    }

    #[test]
    fn migrate_rules_converts_v1_to_v2_and_is_idempotent() {
        let v1 = r#"{
            "name": "V1 Migrated",
            "groups": [
                {"name": "stock", "kind": "stock"},
                {"name": "waste", "kind": "waste"},
                {
                    "name": "foundation",
                    "kind": "foundation",
                    "count": 4,
                    "accept_when_stock_empty": true
                },
                {
                    "name": "tableau",
                    "kind": "tableau",
                    "count": 4,
                    "moves_when_any_empty": "waste"
                }
            ],
            "stock": {
                "to": "waste",
                "only_when_empty": true
            },
            "deal": [
                {"to": "tableau", "count": 4},
                {"to": "stock", "rest": true}
            ]
        }"#;
        // Legacy v1 JSON is rejected directly by v2 Rules::from_json.
        assert!(compile_rules_json(v1).is_err());

        let v2 = migrate_rules(v1).unwrap();
        assert!(v2.contains('\n'), "expected pretty JSON: {v2}");
        assert!(!v2.contains("accept_when_stock_empty"));
        assert!(!v2.contains("moves_when_any_empty"));
        assert!(!v2.contains("only_when_empty"));

        let parsed: serde_json::Value = serde_json::from_str(&v2).unwrap();
        assert_eq!(
            parsed["groups"][2]["can_accept_if"],
            serde_json::json!({"empty": "stock"})
        );
        assert_eq!(
            parsed["groups"][3]["can_leave_if"],
            serde_json::json!({"empty": {"any_in": "waste"}})
        );
        assert_eq!(
            parsed["stock"]["can_deal_if"],
            serde_json::json!({"empty": {"all_in": "waste"}})
        );

        // Migrated rules compile cleanly and re-migrating is idempotent.
        compile_rules_json(&v2).unwrap();
        let solver = Solver::new(&v2).unwrap();
        assert!(solver.rules().contains("can_accept_if"));
        let v2_again = migrate_rules(&v2).unwrap();
        assert_eq!(v2_again, v2);

        // Invalid inputs return clear errors.
        assert!(migrate_rules_impl("{bad").is_err());
        assert!(migrate_rules_impl("[]")
            .unwrap_err()
            .contains("expected top-level rules JSON object"));
    }

    #[test]
    fn v2_cond_rules_compile_and_gate_moves() {
        let v2_rules = r#"{
            "name": "Cond Gate Test",
            "pack": { "suits": ["spades"], "ranks": [1, 2] },
            "groups": [
                { "name": "cell", "kind": "cell", "count": 1 },
                {
                    "name": "foundation",
                    "kind": "foundation",
                    "count": 1,
                    "can_accept_if": { "empty": { "all_in": "cell" } }
                },
                { "name": "tableau", "kind": "tableau", "count": 1 }
            ],
            "deal": [
                { "to": "cell", "count": 1 },
                { "to": "tableau", "count": 1 }
            ]
        }"#;
        let solver = Solver::new(v2_rules).unwrap();
        let pos = r#"{"piles":{"cell":[["AS"]],"foundation":[[]],"tableau":[["2S"]]}}"#;
        // Cell is occupied, so foundation refuses AS until cell is empty; only cell->tableau or
        // AS->foundation? Foundation accepts AS, wait: AS is in cell, 2S is in tableau.
        // Legal moves from cell: AS cannot go to foundation while cell is non-empty!
        // Wait: `empty: { all_in: "cell" }` is evaluated before the move, so AS in cell is blocked
        // from moving to foundation directly. Let's check legal steps.
        let legal: Vec<Step> = serde_json::from_str(&solver.legal_steps(pos).unwrap()).unwrap();
        assert!(
            legal.iter().all(|s| !matches!(
                s,
                Step::Move { to, .. } if to.group == "foundation"
            )),
            "expected foundation move to be gated while cell is non-empty: {legal:?}"
        );

        // Once cell is empty and tableau has AS, foundation accepts AS.
        let ready = r#"{"piles":{"cell":[[]],"foundation":[[]],"tableau":[["2S","AS"]]}}"#;
        let solved: serde_json::Value = serde_json::from_str(
            &solver
                .solve(ready, Some(r#"{"max_states":100}"#.into()))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(solved["outcome"], "solved");
    }

    #[test]
    fn structured_rules_error_messages() {
        let unknown_refill = r#"{
            "name": "Bad Refill",
            "groups": [
                {"name": "tableau", "kind": "tableau", "refill_from": "missing_group"}
            ]
        }"#;
        let err = compile_rules_json(unknown_refill).unwrap_err();
        assert!(err.contains("/groups/0/refill_from/0"), "{err}");
        assert!(err.contains("missing_group"), "{err}");

        let zero_count = r#"{
            "name": "Zero Count",
            "groups": [
                {"name": "cell", "kind": "cell", "count": 0}
            ]
        }"#;
        let err2 = compile_rules_json(zero_count).unwrap_err();
        assert!(err2.contains("/groups/0/count"), "{err2}");
    }

    #[test]
    fn timeout_ms_bounds_all_search_endpoints() {
        let fc = Solver::from_preset("freecell").unwrap();
        let ms1 = fc.deal_microsoft(1).unwrap();
        let r0: serde_json::Value = serde_json::from_str(
            &fc.solve(&ms1, Some(r#"{"timeout_ms":0,"max_states":200000}"#.into()))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(r0["outcome"], "gave-up");
        assert_eq!(r0["states"], 0);

        let ps = Solver::from_preset("poker-squares").unwrap();
        let pstate = ps.deal(1.0);
        let b0: serde_json::Value = serde_json::from_str(
            &ps.best(
                &pstate,
                Some(r#"{"timeout_ms":0,"max_states":5000}"#.into()),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(b0["proven"], false);
        assert_eq!(b0["states"], 0);

        let h0: serde_json::Value = serde_json::from_str(
            &fc.hint(
                &ms1,
                Some(r#"{"samples":1,"solve":{"timeout_ms":0,"max_states":200000}}"#.into()),
            )
            .unwrap(),
        )
        .unwrap();
        assert!(h0.is_null(), "{h0}");

        let hr0: serde_json::Value = serde_json::from_str(
            &fc.hints(
                &ms1,
                Some(r#"{"samples":1,"solve":{"timeout_ms":0,"max_states":200000}}"#.into()),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(hr0["gave_up_samples"], 1);
        assert_eq!(hr0["solved_samples"], 0);

        let g0: serde_json::Value = serde_json::from_str(
            &fc.grade(
                &ms1,
                Some(r#"{"playouts":0,"solve":{"timeout_ms":0,"max_states":200000}}"#.into()),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(g0["status"], "unknown");
        assert_eq!(g0["states"], 0);

        let fd0: serde_json::Value = serde_json::from_str(
            &fc.find_deal(Some(
                r#"{"start_seed":1,"max_attempts":2,"grade":{"solve":{"timeout_ms":0,"max_states":200000}}}"#
                    .into(),
            ))
            .unwrap(),
        )
        .unwrap();
        assert!(fd0.is_null(), "{fd0}");

        let lw0: serde_json::Value = serde_json::from_str(
            &fc.last_winnable(
                &ms1,
                "[]",
                Some(r#"{"timeout_ms":0,"max_states":200000}"#.into()),
            )
            .unwrap(),
        )
        .unwrap();
        assert!(lw0["index"].is_null(), "{lw0}");
        assert_eq!(lw0["states"], 0);
    }

    #[test]
    fn invalid_inputs_return_clear_errors() {
        assert!(compile_preset("no-such-preset")
            .unwrap_err()
            .contains("no preset"));
        assert!(compile_preset_with("klondike", "{bad").is_err());
        assert!(parse_cards_json(r#"["ZZ"]"#).is_err());
        assert!(parse_opts_json::<SolveOptions>(Some("{bad")).is_err());
        assert!(format_step_json(r#"{"type":"nope"}"#).is_err());

        let fc = Game::new(presets::freecell()).unwrap();
        assert!(fc.state_from_json("{bad").is_err());
        let deal = fc.deal(1);
        assert!(fc.play_step(&mut deal.clone(), &Step::Deal).is_err());
    }
}
