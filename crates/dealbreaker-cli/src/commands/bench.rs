//! `bench` subcommand: batch solving and score maximization across seed ranges.

use std::time::Instant;

use dealbreaker::{maximize, solve, Game, Outcome};

use crate::args::Args;
use crate::commands::{deal_for_seed, load_game, parse_seed_range, run_bench, search_opts};

const BENCH_FLAGS: &[&str] = &[
    "--seeds",
    "--microsoft",
    "--best",
    "--jobs",
    "--max-states",
    "--timeout-ms",
    "--strategy",
    "--no-autoplay",
    "--no-shorten",
    "--search",
    "--json",
    "--verbose",
];

pub fn bench_cmd(a: &Args, cmd: &str) -> Result<(), String> {
    a.check_allowed("bench", BENCH_FLAGS)?;
    let g = load_game(a.game(cmd)?, a)?;
    if a.has("--best") {
        bench_best(&g, a)
    } else {
        bench_solve(&g, a)
    }
}

fn bench_best(g: &Game, a: &Args) -> Result<(), String> {
    if !g.is_scored() {
        return Err(format!("{} isn't played for points", g.name()));
    }
    let (lo, hi) = parse_seed_range(a.get("--seeds").unwrap_or("1..100"))?;
    let o = search_opts(a)?;
    let jobs = a.num::<usize>("--jobs")?;
    let t = Instant::now();
    let run_one = |seed: u64| {
        let s = g.deal(seed);
        let t1 = Instant::now();
        let r = maximize(g, &s, &o);
        (
            seed,
            r.score,
            r.proven,
            r.states,
            t1.elapsed().as_secs_f64(),
        )
    };
    let results: Vec<_> = run_bench(lo..=hi, jobs, run_one)?;
    let (mut total, mut proven, mut states) = (0u64, 0u32, 0u64);
    let (mut lowest, mut highest) = (u32::MAX, 0u32);
    for (seed, score, is_proven, st, dt) in results {
        total += score as u64;
        proven += is_proven as u32;
        states += st;
        lowest = lowest.min(score);
        highest = highest.max(score);
        if a.has("--verbose") {
            println!(
                "{seed}: {score} points{} ({st} states, {dt:.3}s)",
                if is_proven { " (proven)" } else { "" },
            );
        }
    }
    let n = (hi as u128 - lo as u128 + 1) as u64;
    let secs = t.elapsed().as_secs_f64();
    let mean = total as f64 / n as f64;
    if a.has("--json") {
        let out = serde_json::json!({
            "game": g.name(), "deals": n, "mean_score": mean, "lowest": lowest,
            "highest": highest, "proven": proven, "states": states, "seconds": secs,
        });
        println!("{out}");
    } else {
        println!(
            "{}: {n} deals: mean {mean:.1} points (lowest {lowest}, highest {highest}), \
             {proven} proven best; {:.0} states/deal, {:.3}s/deal",
            g.name(),
            states as f64 / n as f64,
            secs / n as f64,
        );
    }
    Ok(())
}

fn bench_solve(g: &Game, a: &Args) -> Result<(), String> {
    let (lo, hi) = parse_seed_range(a.get("--seeds").unwrap_or("1..100"))?;
    let o = search_opts(a)?;
    let jobs = a.num::<usize>("--jobs")?;
    let ms = a.has("--microsoft");
    let t = Instant::now();
    let run_one = |seed: u64| -> Result<(u64, &'static str, u64, usize, f64), String> {
        let s = deal_for_seed(g, seed, ms)?;
        let t1 = Instant::now();
        let r = solve(g, &s, &o);
        let dt = t1.elapsed().as_secs_f64();
        let steps = match &r.outcome {
            Outcome::Solved(m) => g.steps(&s, m).len(),
            _ => 0,
        };
        Ok((seed, r.outcome.label(), r.states, steps, dt))
    };
    let raw: Vec<Result<_, String>> = run_bench(lo..=hi, jobs, run_one)?;
    let (mut solved, mut unsolvable, mut gaveup) = (0, 0, 0);
    let mut states = 0u64;
    let mut steps_total = 0usize;
    let mut worst = (0f64, 0u64);
    for item in raw {
        let (seed, label, st, steps, dt) = item?;
        if dt > worst.0 {
            worst = (dt, seed);
        }
        states += st;
        match label {
            "solved" => {
                solved += 1;
                steps_total += steps;
            }
            "unsolvable" => unsolvable += 1,
            _ => gaveup += 1,
        }
        if a.has("--verbose") {
            println!("{seed}: {label} ({st} states, {dt:.3}s)");
        }
    }
    let n = (hi as u128 - lo as u128 + 1) as u64;
    let secs = t.elapsed().as_secs_f64();
    if a.has("--json") {
        let out = serde_json::json!({
            "game": g.name(), "deals": n, "solved": solved, "unsolvable": unsolvable,
            "gave_up": gaveup, "states": states, "seconds": secs,
            "mean_steps": if solved > 0 { steps_total as f64 / solved as f64 } else { 0.0 },
        });
        println!("{out}");
    } else {
        println!(
            "{}: {n} deals: {solved} solved, {unsolvable} unsolvable, {gaveup} gave up; \
             {:.0} states/deal, {:.1} steps/solution, {:.3}s/deal (slowest: seed {} {:.2}s)",
            g.name(),
            states as f64 / n as f64,
            if solved > 0 {
                steps_total as f64 / solved as f64
            } else {
                0.0
            },
            secs / n as f64,
            worst.1,
            worst.0,
        );
    }
    Ok(())
}
