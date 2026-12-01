//! Shared JSON DTOs and parsing/formatting helpers used by the CLI and language bindings.

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::{presets, Card, Game, MaxResult, Outcome, SolveResult, State, Step, Strategy};

/// Summary entry for a built-in preset game.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PresetEntry {
    /// Preset identifier (e.g. `"freecell"`).
    pub id: &'static str,
    /// Human-readable game name (e.g. `"FreeCell"`).
    pub name: String,
}

/// Return all built-in presets as [`PresetEntry`] records.
pub fn presets_list() -> Vec<PresetEntry> {
    presets::PRESETS
        .iter()
        .map(|p| PresetEntry {
            id: p.id,
            name: (p.rules)().name,
        })
        .collect()
}

/// Return all built-in presets serialized as a JSON array.
pub fn presets_json() -> String {
    to_json(&presets_list())
}

/// JSON output DTO for a `solve` call.
#[derive(Debug, Clone, Serialize)]
pub struct SolveOut {
    /// `"solved"`, `"unsolvable"`, or `"gave-up"`.
    pub outcome: &'static str,
    /// Number of distinct positions visited.
    pub states: u64,
    /// Winning sequence of steps, when solved and requested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<Step>>,
}

impl SolveOut {
    /// Build a [`SolveOut`] from a [`SolveResult`], optionally expanding winning moves into steps.
    pub fn from_result(
        game: &Game,
        start: &State,
        res: &SolveResult,
        include_steps: bool,
    ) -> SolveOut {
        let steps = if include_steps {
            match &res.outcome {
                Outcome::Solved(moves) => Some(game.steps(start, moves)),
                _ => None,
            }
        } else {
            None
        };
        SolveOut {
            outcome: res.outcome.label(),
            states: res.states,
            steps,
        }
    }
}

/// JSON output DTO for a `best` (`maximize`) call.
#[derive(Debug, Clone, Serialize)]
pub struct BestOut {
    /// Best final score found.
    pub score: u32,
    /// Whether optimality was proven within the search budget.
    pub proven: bool,
    /// Number of positions searched.
    pub states: u64,
    /// Line of play achieving `score`.
    pub steps: Vec<Step>,
}

impl BestOut {
    /// Build a [`BestOut`] from a [`MaxResult`].
    pub fn from_result(game: &Game, start: &State, res: &MaxResult) -> BestOut {
        BestOut {
            score: res.score,
            proven: res.proven,
            states: res.states,
            steps: game.steps(start, &res.moves),
        }
    }
}

/// Parse an optional JSON options string, treating `None` or empty/whitespace-only input as `T::default()`.
pub fn parse_opts_json<T: DeserializeOwned + Default>(raw: Option<&str>) -> Result<T, String> {
    match raw.map(str::trim) {
        None | Some("") => Ok(T::default()),
        Some(json) => serde_json::from_str(json).map_err(|e| e.to_string()),
    }
}

/// Parse a search strategy name (`"auto"`, `"depth_first"`/`"depth-first"`/`"dfs"`,
/// `"best_first"`/`"best-first"`/`"bfs"`).
pub fn parse_strategy(s: &str) -> Result<Strategy, String> {
    match s {
        "auto" => Ok(Strategy::Auto),
        "depth_first" | "depth-first" | "dfs" => Ok(Strategy::DepthFirst),
        "best_first" | "best-first" | "bfs" => Ok(Strategy::BestFirst),
        other => Err(format!("unknown strategy {other:?}")),
    }
}

/// Parse a JSON array of card codes (e.g. `["AS", "2H"]`) into [`Card`] values.
pub fn parse_cards_json(cards_json: &str) -> Result<Vec<Card>, String> {
    let names: Vec<String> = serde_json::from_str(cards_json).map_err(|e| e.to_string())?;
    names
        .iter()
        .map(|c| c.parse::<Card>().map_err(|e| e.to_string()))
        .collect()
}

/// Format a single serialized [`Step`] JSON object as human-readable text.
pub fn format_step_json(step_json: &str) -> Result<String, String> {
    let step: Step = serde_json::from_str(step_json).map_err(|e| e.to_string())?;
    Ok(step.to_string())
}

/// Serialize `v` to compact JSON, panicking only if `Serialize` itself fails.
pub fn to_json<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).expect("serializable")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{maximize, microsoft_deal, solve, SolveOptions};

    #[test]
    fn presets_list_and_json_match() {
        let list = presets_list();
        assert!(!list.is_empty());
        assert!(list
            .iter()
            .any(|p| p.id == "freecell" && p.name == "FreeCell"));

        let parsed: Vec<serde_json::Value> = serde_json::from_str(&presets_json()).unwrap();
        assert_eq!(parsed.len(), list.len());
        assert_eq!(parsed[0]["id"], list[0].id);
        assert_eq!(parsed[0]["name"], list[0].name);
    }

    #[test]
    fn solve_out_includes_and_omits_steps() {
        let game = Game::new(presets::freecell()).unwrap();
        let start = game.deal_ordered(&microsoft_deal(1)).unwrap();
        let res = solve(&game, &start, &SolveOptions::default().max_states(200_000));
        assert!(res.outcome.is_solved());

        let with_steps = SolveOut::from_result(&game, &start, &res, true);
        assert_eq!(with_steps.outcome, "solved");
        assert!(with_steps.steps.as_ref().is_some_and(|s| !s.is_empty()));
        let json_with: serde_json::Value = serde_json::from_str(&to_json(&with_steps)).unwrap();
        assert!(json_with["steps"].is_array());

        let without_steps = SolveOut::from_result(&game, &start, &res, false);
        assert!(without_steps.steps.is_none());
        let json_without: serde_json::Value =
            serde_json::from_str(&to_json(&without_steps)).unwrap();
        assert!(json_without.get("steps").is_none());
    }

    #[test]
    fn best_out_captures_score_and_steps() {
        let game = Game::new(presets::poker_squares()).unwrap();
        let start = game.deal(1);
        let res = maximize(&game, &start, &SolveOptions::default().max_states(2000));
        let out = BestOut::from_result(&game, &start, &res);
        assert_eq!(out.score, res.score);
        assert_eq!(out.proven, res.proven);
        assert_eq!(out.states, res.states);
        assert_eq!(out.steps.len(), res.moves.len());
        let val: serde_json::Value = serde_json::from_str(&to_json(&out)).unwrap();
        assert_eq!(val["score"], res.score);
        assert_eq!(val["proven"], res.proven);
    }

    #[test]
    fn parse_opts_json_defaults_and_overrides() {
        let none: SolveOptions = parse_opts_json(None).unwrap();
        let blank: SolveOptions = parse_opts_json(Some("  \t\n ")).unwrap();
        assert_eq!(none.max_states, blank.max_states);

        let custom: SolveOptions = parse_opts_json(Some(r#"{"max_states": 42}"#)).unwrap();
        assert_eq!(custom.max_states, 42);

        assert!(parse_opts_json::<SolveOptions>(Some("{bad")).is_err());
    }

    #[test]
    fn parse_strategy_variants() {
        assert_eq!(parse_strategy("auto").unwrap(), Strategy::Auto);
        assert_eq!(parse_strategy("depth_first").unwrap(), Strategy::DepthFirst);
        assert_eq!(parse_strategy("depth-first").unwrap(), Strategy::DepthFirst);
        assert_eq!(parse_strategy("dfs").unwrap(), Strategy::DepthFirst);
        assert_eq!(parse_strategy("best_first").unwrap(), Strategy::BestFirst);
        assert_eq!(parse_strategy("best-first").unwrap(), Strategy::BestFirst);
        assert_eq!(parse_strategy("bfs").unwrap(), Strategy::BestFirst);

        let err = parse_strategy("bogus").unwrap_err();
        assert!(err.contains("unknown strategy"));
    }

    #[test]
    fn parse_cards_and_format_step() {
        let cards = parse_cards_json(r#"["AS", "10H", "KD"]"#).unwrap();
        assert_eq!(cards.len(), 3);
        assert_eq!(cards[0].to_string(), "AS");
        assert_eq!(cards[1].to_string(), "TH");
        assert_eq!(cards[2].to_string(), "KD");

        assert!(parse_cards_json(r#"["ZZ"]"#).is_err());
        assert!(parse_cards_json("not json").is_err());

        let step_text = format_step_json(r#"{"type":"deal"}"#).unwrap();
        assert!(!step_text.is_empty());
        assert!(format_step_json(r#"{"type":"nope"}"#).is_err());
    }
}
