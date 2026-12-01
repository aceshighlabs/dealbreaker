//! `serve` subcommand: long-lived JSONL stdio protocol loop.

use std::io::{self, BufRead, Write};

use dealbreaker::protocol::{parse_cards_json, BestOut, SolveOut};
use dealbreaker::{
    autocomplete, find_deal, grade, hint, hints, last_winnable, maximize, microsoft_deal,
    safe_steps, solve, FindDealOptions, Game, GradeOptions, HintOptions, SolveOptions, State,
    StateData, Step,
};

use crate::args::Args;
use crate::commands::load_game;

pub fn serve_cmd(a: &Args, cmd: &str) -> Result<(), String> {
    a.check_allowed("serve", &["--search"])?;
    let g = load_game(a.game(cmd)?, a)?;
    let stdin = io::stdin();
    let stdout = io::stdout();
    serve_io(&g, stdin.lock(), stdout.lock())
}

/// Long-lived JSONL stdio loop: one JSON request per line, one JSON response per line.
pub(crate) fn serve_io<R: BufRead, W: Write>(
    game: &Game,
    reader: R,
    mut writer: W,
) -> Result<(), String> {
    let mut out_buf = Vec::with_capacity(256);
    for line in reader.lines() {
        let line = line.map_err(|e| format!("stdin read error: {e}"))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (resp, quit) = handle_serve_line(game, trimmed);
        out_buf.clear();
        serde_json::to_writer(&mut out_buf, &resp)
            .map_err(|e| format!("stdout write error: {e}"))?;
        out_buf.push(b'\n');
        writer
            .write_all(&out_buf)
            .and_then(|()| writer.flush())
            .map_err(|e| format!("stdout write error: {e}"))?;
        if quit {
            break;
        }
    }
    Ok(())
}

fn parse_state_data(obj: &serde_json::Map<String, serde_json::Value>) -> Result<StateData, String> {
    let v = obj
        .get("state")
        .ok_or_else(|| "missing \"state\"".to_string())?;
    serde_json::from_value(v.clone()).map_err(|e| format!("invalid state: {e}"))
}

fn parse_state(
    game: &Game,
    obj: &serde_json::Map<String, serde_json::Value>,
) -> Result<State, String> {
    let data = parse_state_data(obj)?;
    game.state_from_data(&data).map_err(|e| e.to_string())
}

macro_rules! parse_opt_field {
    ($obj:expr, $ty:ty) => {
        match $obj.get("options") {
            Some(v) => serde_json::from_value::<$ty>(v.clone())
                .map_err(|e| format!("invalid options: {e}"))?,
            None => <$ty>::default(),
        }
    };
}

fn handle_serve_line(game: &Game, line: &str) -> (serde_json::Value, bool) {
    let val: serde_json::Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => {
            return (
                serde_json::json!({ "ok": false, "error": format!("invalid JSON: {e}") }),
                false,
            );
        }
    };
    let id = val.get("id").cloned();
    let wrap_err = |msg: String| {
        let mut out = serde_json::json!({ "ok": false, "error": msg });
        if let Some(ref id) = id {
            out["id"] = id.clone();
        }
        out
    };
    let Some(obj) = val.as_object() else {
        return (wrap_err("request must be a JSON object".into()), false);
    };
    let Some(cmd) = obj.get("cmd").and_then(serde_json::Value::as_str) else {
        return (wrap_err("missing string field \"cmd\"".into()), false);
    };
    let mut quit = false;
    let res: Result<serde_json::Value, String> = match cmd {
        "quit" => {
            quit = true;
            Ok(serde_json::json!({ "ok": true }))
        }
        "rules" => Ok(serde_json::json!({ "ok": true, "rules": game.rules() })),
        "deal" => (|| {
            let state = if let Some(ms) = obj.get("ms") {
                let n = ms
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or_else(|| "\"ms\" must be a non-negative 32-bit integer".to_string())?;
                game.deal_ordered(&microsoft_deal(n))
                    .map_err(|e| e.to_string())?
            } else if let Some(cards_val) = obj.get("cards") {
                let cards = parse_cards_json(&cards_val.to_string())
                    .map_err(|e| format!("invalid \"cards\": {e}"))?;
                game.deal_ordered(&cards).map_err(|e| e.to_string())?
            } else {
                let seed = match obj.get("seed") {
                    Some(v) => v
                        .as_u64()
                        .ok_or_else(|| "\"seed\" must be a non-negative integer".to_string())?,
                    None => 1,
                };
                game.deal(seed)
            };
            Ok(serde_json::json!({ "ok": true, "state": game.state_to_data(&state) }))
        })(),
        "validate" => parse_state(game, obj).map(|_| serde_json::json!({ "ok": true })),
        "is_won" => parse_state(game, obj)
            .map(|s| serde_json::json!({ "ok": true, "won": game.is_won(&s) })),
        "score" => parse_state(game, obj)
            .map(|s| serde_json::json!({ "ok": true, "score": game.score(&s) })),
        "legal_steps" => parse_state(game, obj)
            .map(|s| serde_json::json!({ "ok": true, "steps": game.legal_steps(&s) })),
        "play_step" => (|| {
            let mut s = parse_state(game, obj)?;
            let step_val = obj
                .get("step")
                .ok_or_else(|| "missing \"step\"".to_string())?;
            let step: Step = serde_json::from_value(step_val.clone())
                .map_err(|e| format!("invalid step: {e}"))?;
            game.play_step(&mut s, &step).map_err(|e| e.to_string())?;
            let mut out = serde_json::json!({
                "ok": true,
                "state": game.state_to_data(&s),
                "won": game.is_won(&s),
            });
            if let Some(sc) = game.score(&s) {
                out["score"] = serde_json::json!(sc);
            }
            Ok(out)
        })(),
        "solve" => (|| {
            let s = parse_state(game, obj)?;
            let opts = parse_opt_field!(obj, SolveOptions);
            let include_steps = match obj.get("steps") {
                Some(v) => v
                    .as_bool()
                    .ok_or_else(|| "\"steps\" must be a boolean".to_string())?,
                None => true,
            };
            let r = solve(game, &s, &opts);
            let mut out = serde_json::to_value(SolveOut::from_result(game, &s, &r, include_steps))
                .map_err(|e| e.to_string())?;
            out["ok"] = serde_json::json!(true);
            Ok(out)
        })(),
        "best" => (|| {
            if !game.is_scored() {
                return Err(format!("{} isn't played for points", game.name()));
            }
            let s = parse_state(game, obj)?;
            let opts = parse_opt_field!(obj, SolveOptions);
            let r = maximize(game, &s, &opts);
            let mut out = serde_json::to_value(BestOut::from_result(game, &s, &r))
                .map_err(|e| e.to_string())?;
            out["ok"] = serde_json::json!(true);
            Ok(out)
        })(),
        "hint" => (|| {
            let data = parse_state_data(obj)?;
            let s = game
                .hint_state_from_data(&data)
                .map_err(|e| e.to_string())?;
            let opts = parse_opt_field!(obj, HintOptions);
            Ok(serde_json::json!({ "ok": true, "hint": hint(game, &s, &opts) }))
        })(),
        "hints" => (|| {
            let data = parse_state_data(obj)?;
            let s = game
                .hint_state_from_data(&data)
                .map_err(|e| e.to_string())?;
            let opts = parse_opt_field!(obj, HintOptions);
            Ok(serde_json::json!({ "ok": true, "report": hints(game, &s, &opts) }))
        })(),
        "grade" => (|| {
            let s = parse_state(game, obj)?;
            let opts = parse_opt_field!(obj, GradeOptions);
            Ok(serde_json::json!({ "ok": true, "grade": grade(game, &s, &opts) }))
        })(),
        "find_deal" => (|| {
            let opts = parse_opt_field!(obj, FindDealOptions);
            Ok(serde_json::json!({ "ok": true, "deal": find_deal(game, &opts) }))
        })(),
        "safe_steps" => parse_state(game, obj)
            .map(|s| serde_json::json!({ "ok": true, "steps": safe_steps(game, &s) })),
        "autocomplete" => parse_state(game, obj).map(|s| {
            let ac = autocomplete(game, &s);
            serde_json::json!({
                "ok": true,
                "completes_game": ac.completes_game,
                "steps": ac.steps,
            })
        }),
        "describe_step" => (|| {
            let s = parse_state(game, obj)?;
            let step_val = obj
                .get("step")
                .ok_or_else(|| "missing \"step\"".to_string())?;
            let step: Step = serde_json::from_value(step_val.clone())
                .map_err(|e| format!("invalid step: {e}"))?;
            let (details, next) = game.describe_step(&s, &step).map_err(|e| e.to_string())?;
            Ok(serde_json::json!({
                "ok": true,
                "details": details,
                "state": game.state_to_data(&next),
            }))
        })(),
        "describe_steps" => (|| {
            let s = parse_state(game, obj)?;
            let steps_val = obj
                .get("steps")
                .ok_or_else(|| "missing \"steps\"".to_string())?;
            let steps: Vec<Step> = serde_json::from_value(steps_val.clone())
                .map_err(|e| format!("invalid steps: {e}"))?;
            let details = game.describe_steps(&s, &steps).map_err(|e| e.to_string())?;
            Ok(serde_json::json!({ "ok": true, "details": details }))
        })(),
        "last_winnable" => (|| {
            let s = parse_state(game, obj)?;
            let hist_val = obj
                .get("history")
                .ok_or_else(|| "missing \"history\"".to_string())?;
            let history: Vec<Step> = serde_json::from_value(hist_val.clone())
                .map_err(|e| format!("invalid history: {e}"))?;
            let opts = parse_opt_field!(obj, SolveOptions);
            let res = last_winnable(game, &s, &history, &opts).map_err(|e| e.to_string())?;
            Ok(serde_json::json!({
                "ok": true,
                "index": res.index,
                "undo_steps": res.undo_steps,
                "states": res.states,
            }))
        })(),
        other => Err(format!("unknown cmd {other:?}")),
    };
    let mut out = match res {
        Ok(v) => v,
        Err(e) => wrap_err(e),
    };
    if let Some(id) = id {
        out["id"] = id;
    }
    (out, quit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dealbreaker::presets;

    #[test]
    fn serve_io_handles_commands_and_errors() {
        let fc = Game::new(presets::freecell()).unwrap();
        let deal = fc.deal_ordered(&microsoft_deal(1)).unwrap();
        let state_json = serde_json::to_string(&fc.state_to_data(&deal)).unwrap();
        let legal = fc.legal_steps(&deal);
        let step_json = serde_json::to_string(&legal[0]).unwrap();

        let input = format!(
            "\n\
             not json\n\
             {{\"id\":1,\"cmd\":\"rules\"}}\n\
             {{\"id\":2,\"cmd\":\"deal\",\"ms\":1}}\n\
             {{\"id\":3,\"cmd\":\"validate\",\"state\":{state_json}}}\n\
             {{\"id\":4,\"cmd\":\"legal_steps\",\"state\":{state_json}}}\n\
             {{\"id\":5,\"cmd\":\"play_step\",\"state\":{state_json},\"step\":{step_json}}}\n\
             {{\"id\":6,\"cmd\":\"solve\",\"state\":{state_json},\"options\":{{\"max_states\":50000}}}}\n\
             {{\"id\":7,\"cmd\":\"hint\",\"state\":{state_json},\"options\":{{\"samples\":1}}}}\n\
             {{\"id\":8,\"cmd\":\"is_won\",\"state\":{state_json}}}\n\
             {{\"id\":9,\"cmd\":\"score\",\"state\":{state_json}}}\n\
             {{\"id\":10,\"cmd\":\"best\",\"state\":{state_json}}}\n\
             {{\"id\":11,\"cmd\":\"bogus\"}}\n\
             {{\"id\":12,\"cmd\":\"quit\"}}\n\
             {{\"id\":13,\"cmd\":\"rules\"}}\n"
        );
        let mut out = Vec::new();
        serve_io(&fc, input.as_bytes(), &mut out).unwrap();
        let lines: Vec<serde_json::Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        // 13 non-empty lines before quit (line 13 after quit is not processed).
        assert_eq!(lines.len(), 13);
        assert_eq!(lines[0]["ok"], false);
        assert_eq!(lines[1]["id"], 1);
        assert_eq!(lines[1]["ok"], true);
        assert!(lines[1]["rules"]["name"].is_string());
        assert_eq!(lines[2]["ok"], true);
        assert!(lines[2]["state"]["piles"].is_object());
        assert_eq!(lines[3]["ok"], true);
        assert_eq!(lines[4]["ok"], true);
        assert!(!lines[4]["steps"].as_array().unwrap().is_empty());
        assert_eq!(lines[5]["ok"], true);
        assert_eq!(lines[5]["won"], false);
        assert_eq!(lines[6]["ok"], true);
        assert_eq!(lines[6]["outcome"], "solved");
        assert!(!lines[6]["steps"].as_array().unwrap().is_empty());
        assert_eq!(lines[7]["ok"], true);
        assert!(lines[7]["hint"].is_object());
        assert_eq!(lines[8]["won"], false);
        assert!(lines[9]["score"].is_null());
        assert_eq!(lines[10]["ok"], false);
        assert_eq!(lines[11]["ok"], false);
        assert_eq!(lines[12]["id"], 12);
        assert_eq!(lines[12]["ok"], true);

        // Scored game: `best` works.
        let ps = Game::new(presets::poker_squares()).unwrap();
        let ps_state = serde_json::to_string(&ps.state_to_data(&ps.deal(1))).unwrap();
        let ps_in = format!(
            "{{\"cmd\":\"best\",\"state\":{ps_state},\"options\":{{\"max_states\":1000}}}}\n"
        );
        let mut ps_out = Vec::new();
        serve_io(&ps, ps_in.as_bytes(), &mut ps_out).unwrap();
        let ps_resp: serde_json::Value = serde_json::from_slice(&ps_out).unwrap();
        assert_eq!(ps_resp["ok"], true);
        assert!(ps_resp["score"].as_u64().unwrap() > 0);

        // App-dev serve commands: hints, grade, find_deal, safe_steps, autocomplete,
        // describe_step, describe_steps, last_winnable.
        let steps_arr = format!("[{step_json}]");
        let extra_in = format!(
            "{{\"id\":1,\"cmd\":\"hints\",\"state\":{state_json},\"options\":{{\"samples\":1}}}}\n\
             {{\"id\":2,\"cmd\":\"grade\",\"state\":{state_json},\"options\":{{\"playouts\":4}}}}\n\
             {{\"id\":3,\"cmd\":\"find_deal\",\"options\":{{\"start_seed\":1,\"max_attempts\":5}}}}\n\
             {{\"id\":4,\"cmd\":\"safe_steps\",\"state\":{state_json}}}\n\
             {{\"id\":5,\"cmd\":\"autocomplete\",\"state\":{state_json}}}\n\
             {{\"id\":6,\"cmd\":\"describe_step\",\"state\":{state_json},\"step\":{step_json}}}\n\
             {{\"id\":7,\"cmd\":\"describe_steps\",\"state\":{state_json},\"steps\":{steps_arr}}}\n\
             {{\"id\":8,\"cmd\":\"last_winnable\",\"state\":{state_json},\"history\":{steps_arr},\"options\":{{\"max_states\":200000}}}}\n"
        );
        let mut extra_out = Vec::new();
        serve_io(&fc, extra_in.as_bytes(), &mut extra_out).unwrap();
        let extra_lines: Vec<serde_json::Value> = String::from_utf8(extra_out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(extra_lines.len(), 8);
        assert_eq!(extra_lines[0]["report"]["solved_samples"], 1);
        assert_eq!(extra_lines[1]["grade"]["status"], "solvable");
        assert_eq!(extra_lines[2]["deal"]["seed"], 1);
        assert!(extra_lines[3]["steps"].is_array());
        assert_eq!(extra_lines[4]["completes_game"], false);
        assert!(!extra_lines[5]["details"]["cards"]
            .as_array()
            .unwrap()
            .is_empty());
        assert_eq!(extra_lines[6]["details"].as_array().unwrap().len(), 1);
        assert!(extra_lines[7]["states"].is_u64());

        // `solve` with `"steps": false` omits steps; non-boolean `"steps"` errors.
        let steps_opt_in = format!(
            "{{\"id\":1,\"cmd\":\"solve\",\"state\":{state_json},\"options\":{{\"max_states\":50000,\"shorten\":false}},\"steps\":false}}\n\
             {{\"id\":2,\"cmd\":\"solve\",\"state\":{state_json},\"steps\":\"no\"}}\n"
        );
        let mut steps_opt_out = Vec::new();
        serve_io(&fc, steps_opt_in.as_bytes(), &mut steps_opt_out).unwrap();
        let steps_opt_lines: Vec<serde_json::Value> = String::from_utf8(steps_opt_out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(steps_opt_lines.len(), 2);
        assert_eq!(steps_opt_lines[0]["ok"], true);
        assert_eq!(steps_opt_lines[0]["outcome"], "solved");
        assert!(steps_opt_lines[0].get("steps").is_none());
        assert_eq!(steps_opt_lines[1]["ok"], false);
        assert!(steps_opt_lines[1]["error"]
            .as_str()
            .unwrap()
            .contains("boolean"));
    }
}
