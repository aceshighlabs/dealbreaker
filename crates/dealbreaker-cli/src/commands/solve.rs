//! `solve` and `best` subcommands.

use std::time::Instant;

use dealbreaker::protocol::BestOut;
use dealbreaker::{maximize, solve, Outcome};

use crate::args::Args;
use crate::commands::{check_not_both_stdin, load_deal, load_game, search_opts};

const SOLVE_FLAGS: &[&str] = &[
    "--seed",
    "--ms",
    "--state",
    "--max-states",
    "--timeout-ms",
    "--strategy",
    "--no-autoplay",
    "--no-shorten",
    "--search",
    "--json",
];

pub fn solve_cmd(a: &Args, cmd: &str) -> Result<(), String> {
    a.check_allowed("solve", SOLVE_FLAGS)?;
    let spec = a.game(cmd)?;
    check_not_both_stdin(spec, a)?;
    let g = load_game(spec, a)?;
    let s = load_deal(&g, a)?;
    let t = Instant::now();
    let r = solve(&g, &s, &search_opts(a)?);
    let secs = t.elapsed().as_secs_f64();
    if a.has("--json") {
        let steps = match &r.outcome {
            Outcome::Solved(m) => Some(g.steps(&s, m)),
            _ => None,
        };
        let out = serde_json::json!({
            "game": g.name(),
            "outcome": r.outcome.label(),
            "states": r.states,
            "seconds": secs,
            "steps": steps,
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
    } else {
        print!("{}", g.render(&s));
        println!();
        match &r.outcome {
            Outcome::Solved(m) => {
                let steps = g.steps(&s, m);
                for (i, st) in steps.iter().enumerate() {
                    println!("{:>4}. {st}", i + 1);
                }
                println!(
                    "\nsolved in {} steps ({} states, {secs:.3}s)",
                    steps.len(),
                    r.states
                );
            }
            Outcome::Unsolvable => println!("unsolvable ({} states, {secs:.3}s)", r.states),
            Outcome::GaveUp => println!("gave up after {} states ({secs:.3}s)", r.states),
        }
    }
    Ok(())
}

pub fn best_cmd(a: &Args, cmd: &str) -> Result<(), String> {
    a.check_allowed("best", SOLVE_FLAGS)?;
    let spec = a.game(cmd)?;
    check_not_both_stdin(spec, a)?;
    let g = load_game(spec, a)?;
    if !g.is_scored() {
        return Err(format!("{} isn't played for points", g.name()));
    }
    let s = load_deal(&g, a)?;
    let t = Instant::now();
    let r = maximize(&g, &s, &search_opts(a)?);
    let secs = t.elapsed().as_secs_f64();
    if a.has("--json") {
        let dto = BestOut::from_result(&g, &s, &r);
        let mut out = serde_json::to_value(&dto).unwrap();
        out["game"] = serde_json::json!(g.name());
        out["seconds"] = serde_json::json!(secs);
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
    } else {
        let steps = g.steps(&s, &r.moves);
        let mut end = s.clone();
        for &m in &r.moves {
            g.play(&mut end, m).map_err(|e| e.to_string())?;
        }
        for (i, st) in steps.iter().enumerate() {
            println!("{:>4}. {st}", i + 1);
        }
        println!();
        print!("{}", g.render(&end));
        println!(
            "\n{} points{} ({} states, {secs:.3}s)",
            r.score,
            if r.proven {
                ", the most possible"
            } else {
                ", best found"
            },
            r.states
        );
    }
    Ok(())
}
