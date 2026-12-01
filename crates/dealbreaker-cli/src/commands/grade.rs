//! `grade` subcommand: difficulty and solvability grading for single deals and batches.

use std::time::Instant;

use dealbreaker::{finalize_batch, grade, DealGrade, DifficultyCutoffs, GradeOptions};

use crate::args::Args;
use crate::commands::{
    check_not_both_stdin, deal_for_seed, load_deal, load_game, parse_seed_range, run_bench,
    search_opts,
};

fn format_deal_grade(gr: &DealGrade, secs: Option<f64>) -> String {
    let timing = secs.map(|s| format!(", {s:.3}s")).unwrap_or_default();
    match gr {
        DealGrade::Solvable {
            difficulty,
            metrics,
        } => {
            let wr = metrics
                .playout_win_rate
                .map(|r| format!(", playout {:.0}%", r * 100.0))
                .unwrap_or_default();
            format!(
                "{difficulty} (score {:.2}{wr}, {} states, {} steps{timing})",
                metrics.score, metrics.states, metrics.steps
            )
        }
        DealGrade::Unsolvable { states } => format!("unsolvable ({states} states{timing})"),
        DealGrade::Unknown { states } => format!("unknown ({states} states{timing})"),
        _ => match secs {
            Some(s) => format!("{} ({s:.3}s)", gr.label()),
            None => gr.label().to_string(),
        },
    }
}

pub fn grade_cmd(a: &Args, cmd: &str) -> Result<(), String> {
    a.check_allowed(
        "grade",
        &[
            "--seed",
            "--ms",
            "--state",
            "--seeds",
            "--microsoft",
            "--playouts",
            "--cutoffs",
            "--jobs",
            "--max-states",
            "--timeout-ms",
            "--strategy",
            "--no-autoplay",
            "--no-shorten",
            "--search",
            "--json",
            "--verbose",
        ],
    )?;
    let spec = a.game(cmd)?;
    check_not_both_stdin(spec, a)?;
    let g = load_game(spec, a)?;
    let mut solve_o = search_opts(a)?;
    if !a.has("--no-shorten") {
        solve_o.shorten = false;
    }
    let mut go = GradeOptions::default().solve(solve_o);
    if let Some(n) = a.num::<u32>("--playouts")? {
        go.playouts = n;
    }
    if let Some(raw_cut) = a.get("--cutoffs") {
        let (e, m) = raw_cut
            .split_once(',')
            .and_then(|(a, b)| Some((a.trim().parse::<f32>().ok()?, b.trim().parse::<f32>().ok()?)))
            .ok_or_else(|| format!("--cutoffs wants E,M (e.g. 0.35,0.65), got {raw_cut}"))?;
        go.cutoffs = Some(DifficultyCutoffs::new(e, m));
    }

    if let Some(range) = a.get("--seeds") {
        let (lo, hi) = parse_seed_range(range)?;
        let jobs = a.num::<usize>("--jobs")?;
        let ms = a.has("--microsoft");
        let t = Instant::now();
        let run_one = |seed: u64| -> Result<(u64, DealGrade), String> {
            let s = deal_for_seed(&g, seed, ms)?;
            let mut per = go.clone();
            per.seed = seed;
            Ok((seed, grade(&g, &s, &per)))
        };
        let raw: Vec<Result<(u64, DealGrade), String>> = run_bench(lo..=hi, jobs, run_one)?;
        let mut seeds = Vec::with_capacity(raw.len());
        let mut raw_grades = Vec::with_capacity(raw.len());
        for item in raw {
            let (seed, gr) = item?;
            seeds.push(seed);
            raw_grades.push(gr);
        }
        let batch = finalize_batch(raw_grades);
        let secs = t.elapsed().as_secs_f64();
        if a.has("--json") {
            let deals_json: Vec<serde_json::Value> = seeds
                .iter()
                .zip(&batch.deals)
                .map(|(&seed, gr)| {
                    let mut v = serde_json::to_value(gr).unwrap();
                    if let Some(obj) = v.as_object_mut() {
                        obj.insert("seed".into(), serde_json::json!(seed));
                    }
                    v
                })
                .collect();
            let out = serde_json::json!({
                "game": g.name(),
                "seconds": secs,
                "summary": batch.summary,
                "deals": deals_json,
            });
            println!("{}", serde_json::to_string_pretty(&out).unwrap());
        } else {
            if a.has("--verbose") {
                for (&seed, gr) in seeds.iter().zip(&batch.deals) {
                    println!("{seed}: {}", format_deal_grade(gr, None));
                }
            }
            let sm = &batch.summary;
            let gd = sm.game_difficulty.map(|d| d.label()).unwrap_or("unknown");
            let wr_str = sm
                .overall_win_rate
                .map(|r| format!(", est win {:.0}%", r * 100.0))
                .unwrap_or_default();
            let cut_str = sm
                .cutoffs
                .map(|c| format!(", cutoffs {:.2}/{:.2}", c.easy_max, c.medium_max))
                .unwrap_or_default();
            println!(
                "{}: game={gd} (score {:.2}{wr_str}) | {} deals: {} solved ({} easy, {} medium, {} hard), {} unsolvable, {} unknown | median {} states{cut_str} ({secs:.2}s)",
                g.name(),
                sm.game_score,
                sm.deals,
                sm.solved,
                sm.easy,
                sm.medium,
                sm.hard,
                sm.unsolvable,
                sm.unknown,
                sm.median_states,
            );
        }
    } else {
        let s = load_deal(&g, a)?;
        let t = Instant::now();
        let res = grade(&g, &s, &go);
        let secs = t.elapsed().as_secs_f64();
        if a.has("--json") {
            let mut v = serde_json::to_value(&res).unwrap();
            if let Some(obj) = v.as_object_mut() {
                obj.insert("game".into(), serde_json::json!(g.name()));
                obj.insert("seconds".into(), serde_json::json!(secs));
            }
            println!("{}", serde_json::to_string_pretty(&v).unwrap());
        } else {
            println!("{}", format_deal_grade(&res, Some(secs)));
        }
    }
    Ok(())
}
