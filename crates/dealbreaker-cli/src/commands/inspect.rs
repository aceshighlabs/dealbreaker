//! Inspection and interactive single-position subcommands: `list`, `rules`, `validate`,
//! `deal`, `replay`, `hint`, and `version`.

use dealbreaker::protocol::presets_list;
use dealbreaker::{hint, HintOptions, Step};

use crate::args::{Args, VERSION};
use crate::commands::{
    check_not_both_stdin, load_deal, load_game, read_input, search_opts, DEAL_FLAGS,
};

pub fn list(a: &Args) -> Result<(), String> {
    a.check_allowed("list", &[])?;
    for p in presets_list() {
        println!("{:<20} {}", p.id, p.name);
    }
    Ok(())
}

pub fn version(a: &Args) -> Result<(), String> {
    a.check_allowed("version", &[])?;
    println!("dealbreaker {VERSION}");
    Ok(())
}

pub fn rules(a: &Args, cmd: &str) -> Result<(), String> {
    a.check_allowed("rules", &["--search"])?;
    let g = load_game(a.game(cmd)?, a)?;
    println!("{}", g.rules().to_json());
    Ok(())
}

pub fn validate(a: &Args, cmd: &str) -> Result<(), String> {
    a.check_allowed("validate", &["--state", "--search", "--json"])?;
    let spec = a.game(cmd)?;
    check_not_both_stdin(spec, a)?;
    let g = load_game(spec, a)?;
    if let Some(path) = a.get("--state") {
        let text = read_input(path)?;
        g.state_from_json(&text).map_err(|e| e.to_string())?;
    }
    if a.has("--json") {
        println!("{}", serde_json::json!({ "ok": true, "game": g.name() }));
    } else {
        println!("ok ({})", g.name());
    }
    Ok(())
}

pub fn deal(a: &Args, cmd: &str) -> Result<(), String> {
    a.check_allowed("deal", DEAL_FLAGS)?;
    let g = load_game(a.game(cmd)?, a)?;
    let s = load_deal(&g, a)?;
    println!("{}", g.state_to_json(&s));
    Ok(())
}

/// Steps from a JSON array, or from the `steps` field of `solve --json` output.
pub(crate) fn parse_steps(text: &str) -> Result<Vec<Step>, String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let list = match v {
        serde_json::Value::Array(_) => v,
        serde_json::Value::Object(mut o) => match o.remove("steps") {
            Some(s @ serde_json::Value::Array(_)) => s,
            _ => return Err("no \"steps\" array (was the deal solved?)".into()),
        },
        _ => return Err("expected an array of steps".into()),
    };
    serde_json::from_value(list).map_err(|e| e.to_string())
}

pub fn replay(a: &Args, cmd: &str) -> Result<(), String> {
    a.check_allowed(
        "replay",
        &[
            "--seed", "--ms", "--state", "--steps", "--legal", "--json", "--search",
        ],
    )?;
    let spec = a.game(cmd)?;
    let path = a.get("--steps").ok_or("`replay` needs --steps FILE")?;
    let stdin_uses = [Some(spec), a.get("--state"), Some(path)]
        .into_iter()
        .filter(|&p| p == Some("-"))
        .count();
    if stdin_uses > 1 {
        return Err("only one input may be read from stdin (`-`)".into());
    }
    let g = load_game(spec, a)?;
    let mut s = load_deal(&g, a)?;
    let text = read_input(path)?;
    let steps = parse_steps(&text).map_err(|e| format!("{path}: {e}"))?;
    let legal = a.has("--legal");
    let json = a.has("--json");
    let mut positions = Vec::new();
    for i in 0..=steps.len() {
        if i > 0 {
            g.play_step(&mut s, &steps[i - 1])
                .map_err(|e| format!("step {} is not legal: {e}", i))?;
        }
        if json {
            let state: serde_json::Value =
                serde_json::from_str(&g.state_to_json(&s)).map_err(|e| e.to_string())?;
            let mut p = serde_json::json!({
                "index": i,
                "step": if i > 0 { Some(&steps[i - 1]) } else { None },
                "state": state,
            });
            if legal {
                p["legal"] = serde_json::json!(g.legal_steps(&s));
            }
            positions.push(p);
        } else {
            if i > 0 {
                println!("{:>4}. {}", i, steps[i - 1]);
            }
            print!("{}", g.render(&s));
            if legal {
                for st in g.legal_steps(&s) {
                    println!("  legal: {st}");
                }
            }
            println!();
        }
    }
    if json {
        let out = serde_json::json!({ "game": g.name(), "positions": positions });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
    }
    Ok(())
}

pub fn hint_cmd(a: &Args, cmd: &str) -> Result<(), String> {
    a.check_allowed(
        "hint",
        &[
            "--seed",
            "--ms",
            "--state",
            "--max-states",
            "--timeout-ms",
            "--strategy",
            "--no-autoplay",
            "--no-shorten",
            "--search",
            "--samples",
            "--json",
        ],
    )?;
    let spec = a.game(cmd)?;
    check_not_both_stdin(spec, a)?;
    let g = load_game(spec, a)?;
    let s = if let Some(path) = a.get("--state") {
        let text = read_input(path)?;
        g.hint_state_from_json(&text).map_err(|e| e.to_string())?
    } else {
        load_deal(&g, a)?
    };
    let mut o = HintOptions::default().solve(search_opts(a)?);
    if a.get("--max-states").is_none() {
        o.solve.max_states = 100_000;
    }
    if let Some(n) = a.num("--samples")? {
        o.samples = n;
    }
    let res = hint(&g, &s, &o);
    if a.has("--json") {
        let out = serde_json::json!({
            "game": g.name(),
            "hint": res,
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
    } else {
        match res {
            Some(h) => println!("{} (won {} of {} guesses)", h.step, h.wins, h.samples),
            None => println!("no winning line found"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: &str = r#"{"type":"deal"}"#;

    #[test]
    fn steps_from_an_array_or_solve_output() {
        let array = format!("[{STEP},{STEP}]");
        assert_eq!(parse_steps(&array).unwrap().len(), 2);
        let solved = format!(r#"{{"outcome":"solved","steps":[{STEP}]}}"#);
        assert_eq!(parse_steps(&solved).unwrap().len(), 1);
    }

    #[test]
    fn unsolved_output_has_no_steps() {
        let err = parse_steps(r#"{"outcome":"gave-up","steps":null}"#).unwrap_err();
        assert!(err.contains("steps"), "{err}");
        assert!(parse_steps("3").is_err());
        assert!(parse_steps(r#"[{"type":"nonsense"}]"#).is_err());
    }
}
