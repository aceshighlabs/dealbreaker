//! Phase 3A & 3B: Full-Taxonomy Winnability Atlas & 2D Solvability x Playability Landscape.
//!
//! Evaluates all 50 built-in presets (or a requested subset) on shared seeds, measuring:
//! 1. Thoughtful winnability (`solve_with_relaxation`) with conservative 95% Wilson CIs
//! 2. Fair-play forgivingness (`FairPlayPolicy::Heuristic`) + conditional capture rate
//! 3. Human-feasible solution length (`shorten = true`, median & mean steps)
//! 4. Mistake sensitivity ("point of no return") via `last_winnable` along losing playouts
//! 5. Optimal-score distributions via `maximize` for scored presets (`poker-squares`, `cribbage-squares`)
//!
//! Usage:
//!   cargo run --release -p dealbreaker --features parallel --example landscape_atlas -- \
//!     --seeds 1..=100 --max-states 150000 --ponr-samples 15 --out landscape_atlas.json

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

use dealbreaker::{
    last_winnable, maximize, play_fair, presets, safe_steps, solve_with_relaxation,
    FairPlayOptions, FairPlayPolicy, Game, Outcome, SolveOptions, State, Step,
};
use rayon::prelude::*;
use serde::Serialize;

#[derive(Serialize)]
struct AtlasReport {
    seed_start: u64,
    seed_end: u64,
    max_states: u64,
    ponr_samples: usize,
    win_loss_games: Vec<GameLandscape>,
    scored_games: Vec<ScoredLandscape>,
}

#[derive(Serialize)]
struct WilsonInterval {
    lo: f64,
    hi: f64,
}

#[derive(Serialize)]
struct GameLandscape {
    game: String,
    family: &'static str,
    deals: usize,
    solved: usize,
    unsolvable: usize,
    unknown: usize,
    winnability_ci95: WilsonInterval,
    fair_wins: usize,
    fair_win_rate: f64,
    fair_wins_on_solvable: usize,
    conditional_capture: f64,
    mean_short_steps: f64,
    median_short_steps: f64,
    ponr_analyzed: usize,
    median_ponr_step: Option<f64>,
    median_ponr_fraction: Option<f64>,
    seconds: f64,
}

#[derive(Serialize)]
struct ScoredLandscape {
    game: String,
    deals: usize,
    mean_score: f64,
    median_score: f64,
    min_score: u32,
    max_score: u32,
    seconds: f64,
}

fn family_of(id: &str) -> &'static str {
    match id {
        "klondike" | "klondike-draw3" | "klondike-vegas" | "klondike-jokers" | "whitehead"
        | "easthaven" | "king-albert" | "raglan" => "Klondike",
        "freecell" | "bakers-game" | "eight-off" | "seahaven-towers" | "penguin" => "FreeCell",
        "spider" | "spider-2suit" | "spider-1suit" | "spiderette" | "simple-simon" | "scorpion"
        | "wasp" => "Spider & Scorpion",
        "yukon" | "russian" => "Yukon",
        "forty-thieves" | "gypsy" => "Forty Thieves",
        "bakers-dozen" | "beleaguered-castle" | "streets-and-alleys" | "fortress"
        | "flower-garden" | "grandfathers-clock" | "little-spider" | "bisley" => {
            "Open Builders & Fans"
        }
        "canfield" => "Canfield",
        "golf" | "black-hole" | "tripeaks" | "pyramid" | "aces-up" | "elevens" | "nestor"
        | "monte-carlo" | "accordion" => "Removal & Pairing",
        "calculation" | "sir-tommy" | "gaps-single-deal" | "montana" | "cruel"
        | "la-belle-lucie" => "Redeal, Gaps & Builders",
        _ => "Scored",
    }
}

fn wilson_95(k: usize, n: usize) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let z = 1.959963984540054_f64;
    let nf = n as f64;
    let p = k as f64 / nf;
    let z2 = z * z;
    let denom = 1.0 + z2 / nf;
    let center = (p + z2 / (2.0 * nf)) / denom;
    let half = (z * (p * (1.0 - p) / nf + z2 / (4.0 * nf * nf)).sqrt()) / denom;
    (
        (center - half).clamp(0.0, 1.0),
        (center + half).clamp(0.0, 1.0),
    )
}

fn median_f64(vals: &mut [f64]) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| a.total_cmp(b));
    let m = vals.len() / 2;
    if vals.len() % 2 == 1 {
        vals[m]
    } else {
        0.5 * (vals[m - 1] + vals[m])
    }
}

fn parse_range(spec: &str) -> (u64, u64) {
    if let Some((a, b)) = spec.split_once("..=") {
        (a.parse().expect("seed start"), b.parse().expect("seed end"))
    } else if let Some((a, b)) = spec.split_once("..") {
        let lo: u64 = a.parse().expect("seed start");
        let hi: u64 = b.parse().expect("seed end");
        (lo, hi.saturating_sub(1))
    } else {
        let n: u64 = spec.parse().expect("seed count");
        (1, n)
    }
}

fn state_fp(s: &State) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in &s.piles {
        p.len().hash(&mut h);
        for c in p {
            c.hash(&mut h);
        }
    }
    s.redeals_used.hash(&mut h);
    s.base_rank.hash(&mut h);
    s.aux.hash(&mut h);
    h.finish()
}

/// Generate a fast, non-peeking, non-cycling playout trace (up to 150 steps) for `last_winnable`
/// point-of-no-return analysis on deals where the playout loses.
fn record_greedy_playout(game: &Game, start: &State, seed: u64) -> (bool, Vec<Step>) {
    let mut s = start.clone();
    let mut visited: HashSet<u64> = HashSet::new();
    visited.insert(state_fp(&s));
    let mut history: Vec<Step> = Vec::new();
    let mut rng_state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x517c_c1b7_2722_0a95;
    let mut next_u64 = || {
        rng_state ^= rng_state << 13;
        rng_state ^= rng_state >> 7;
        rng_state ^= rng_state << 17;
        rng_state
    };

    while history.len() < 150 {
        if game.is_won(&s) {
            return (true, history);
        }
        let forced = safe_steps(game, &s);
        if !forced.is_empty() {
            for st in forced {
                if history.len() >= 150 || game.play_step(&mut s, &st).is_err() {
                    break;
                }
                history.push(st);
                visited.insert(state_fp(&s));
            }
            continue;
        }
        let moves = game.distinct_moves(&s);
        if moves.is_empty() {
            break;
        }
        // Pick a non-revisiting legal move (preferring non-deal moves over bare deals).
        let mut non_deal: Vec<Step> = Vec::new();
        let mut deals: Vec<Step> = Vec::new();
        for mv in moves {
            let Some(st) = game.steps(&s, &[mv]).into_iter().next() else {
                continue;
            };
            let mut probe = s.clone();
            if game.play_step(&mut probe, &st).is_ok() && !visited.contains(&state_fp(&probe)) {
                if matches!(st, Step::Deal | Step::Redeal) {
                    deals.push(st);
                } else {
                    non_deal.push(st);
                }
            }
        }
        let pool = if !non_deal.is_empty() {
            non_deal
        } else {
            deals
        };
        if pool.is_empty() {
            break;
        }
        let pick = (next_u64() as usize) % pool.len();
        let st = pool[pick].clone();
        if game.play_step(&mut s, &st).is_err() {
            break;
        }
        history.push(st);
        visited.insert(state_fp(&s));
    }
    (game.is_won(&s), history)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut game_filter: Option<Vec<String>> = None;
    let mut seed_start = 1u64;
    let mut seed_end = 100u64;
    let mut max_states = 150_000u64;
    let mut ponr_samples = 15usize;
    let mut out_path: Option<PathBuf> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--games" => {
                i += 1;
                game_filter = Some(
                    args[i]
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect(),
                );
            }
            "--seeds" => {
                i += 1;
                let (lo, hi) = parse_range(&args[i]);
                seed_start = lo;
                seed_end = hi;
            }
            "--max-states" => {
                i += 1;
                max_states = args[i].parse().expect("max-states");
            }
            "--ponr-samples" => {
                i += 1;
                ponr_samples = args[i].parse().expect("ponr-samples");
            }
            "--out" => {
                i += 1;
                out_path = Some(PathBuf::from(&args[i]));
            }
            other => {
                eprintln!("Unknown arg: {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    let game_ids: Vec<String> = match game_filter {
        Some(list) => list,
        None => presets::PRESETS.iter().map(|p| p.id.to_string()).collect(),
    };
    let seeds: Vec<u64> = (seed_start..=seed_end).collect();

    let solve_opts = SolveOptions::default().max_states(max_states).shorten(true);
    let ponr_opts = SolveOptions::default()
        .max_states((max_states / 4).max(20_000))
        .shorten(false);
    let max_opts = SolveOptions::default().max_states(max_states);

    let mut win_loss_games = Vec::new();
    let mut scored_games = Vec::new();

    for id in &game_ids {
        let Some(rules) = presets::preset(id) else {
            eprintln!("Unknown preset: {id}");
            std::process::exit(2);
        };
        let game = Game::new(rules).expect("valid preset");
        let t0 = Instant::now();

        if game.is_scored() {
            let scores: Vec<u32> = seeds
                .par_iter()
                .map(|&seed| {
                    let s = game.deal(seed);
                    maximize(&game, &s, &max_opts).score
                })
                .collect();
            let secs = t0.elapsed().as_secs_f64();
            let mut fscores: Vec<f64> = scores.iter().map(|&x| x as f64).collect();
            let mean_score = fscores.iter().sum::<f64>() / fscores.len().max(1) as f64;
            let median_score = median_f64(&mut fscores);
            let min_score = scores.iter().copied().min().unwrap_or(0);
            let max_score = scores.iter().copied().max().unwrap_or(0);
            eprintln!(
                "{id:20} [SCORED] | N={:3} | mean={mean_score:6.1} med={median_score:6.1} [{min_score}, {max_score}] | {secs:.1}s",
                scores.len()
            );
            scored_games.push(ScoredLandscape {
                game: id.clone(),
                deals: scores.len(),
                mean_score,
                median_score,
                min_score,
                max_score,
                seconds: secs,
            });
            continue;
        }

        struct DealRow {
            seed: u64,
            outcome: &'static str,
            short_steps: Option<usize>,
            fair_won: bool,
        }

        let rows: Vec<DealRow> = seeds
            .par_iter()
            .map(|&seed| {
                let s = game.deal(seed);
                let res = solve_with_relaxation(&game, &s, &solve_opts);
                let (outcome, short_steps) = match res.outcome {
                    Outcome::Solved(moves) => ("solved", Some(game.steps(&s, &moves).len())),
                    Outcome::Unsolvable => ("unsolvable", None),
                    Outcome::GaveUp => ("unknown", None),
                };
                let fair = play_fair(
                    &game,
                    &s,
                    &FairPlayOptions::default()
                        .policy(FairPlayPolicy::Heuristic)
                        .seed(seed),
                );
                DealRow {
                    seed,
                    outcome,
                    short_steps,
                    fair_won: fair.won,
                }
            })
            .collect();

        // Point-of-no-return analysis on up to `ponr_samples` solved deals where a greedy playout loses.
        let ponr_seeds: Vec<u64> = rows
            .iter()
            .filter(|r| r.outcome == "solved" && !r.fair_won)
            .take(ponr_samples)
            .map(|r| r.seed)
            .collect();

        let ponr_results: Vec<(f64, f64)> = ponr_seeds
            .par_iter()
            .filter_map(|&seed| {
                let s = game.deal(seed);
                let (won, history) = record_greedy_playout(&game, &s, seed);
                if won || history.is_empty() {
                    return None;
                }
                let lw = last_winnable(&game, &s, &history, &ponr_opts).ok()?;
                let idx = lw.index?;
                // First blunder occurred at step `idx + 1` out of `history.len()`.
                let step_num = (idx + 1).min(history.len()) as f64;
                let frac = step_num / history.len() as f64;
                Some((step_num, frac))
            })
            .collect();

        let secs = t0.elapsed().as_secs_f64();
        let deals = rows.len();
        let solved = rows.iter().filter(|r| r.outcome == "solved").count();
        let unsolvable = rows.iter().filter(|r| r.outcome == "unsolvable").count();
        let unknown = rows.iter().filter(|r| r.outcome == "unknown").count();
        let (wlo, _) = wilson_95(solved, deals);
        let (_, whi) = wilson_95(solved + unknown, deals);

        let fair_wins = rows.iter().filter(|r| r.fair_won).count();
        let fair_wins_on_solvable = rows
            .iter()
            .filter(|r| r.outcome == "solved" && r.fair_won)
            .count();
        let fair_win_rate = fair_wins as f64 / deals.max(1) as f64;
        let conditional_capture = if solved > 0 {
            fair_wins_on_solvable as f64 / solved as f64
        } else {
            0.0
        };

        let mut step_vals: Vec<f64> = rows
            .iter()
            .filter_map(|r| r.short_steps.map(|x| x as f64))
            .collect();
        let mean_short_steps = if step_vals.is_empty() {
            0.0
        } else {
            step_vals.iter().sum::<f64>() / step_vals.len() as f64
        };
        let median_short_steps = median_f64(&mut step_vals);

        let ponr_analyzed = ponr_results.len();
        let (median_ponr_step, median_ponr_fraction) = if ponr_analyzed > 0 {
            let mut steps_v: Vec<f64> = ponr_results.iter().map(|x| x.0).collect();
            let mut fracs_v: Vec<f64> = ponr_results.iter().map(|x| x.1).collect();
            (
                Some(median_f64(&mut steps_v)),
                Some(median_f64(&mut fracs_v)),
            )
        } else {
            (None, None)
        };

        eprintln!(
            "{id:20} | sol={solved:3} uns={unsolvable:3} unk={unknown:3} [{:5.1}%, {:5.1}%] | fair={:5.1}% cap={:5.1}% | steps={median_short_steps:5.1} | ponr={:5} | {secs:.1}s",
            wlo * 100.0,
            whi * 100.0,
            fair_win_rate * 100.0,
            conditional_capture * 100.0,
            median_ponr_step.map(|x| format!("{x:.1}")).unwrap_or_else(|| "-".into()),
        );

        win_loss_games.push(GameLandscape {
            game: id.clone(),
            family: family_of(id),
            deals,
            solved,
            unsolvable,
            unknown,
            winnability_ci95: WilsonInterval { lo: wlo, hi: whi },
            fair_wins,
            fair_win_rate,
            fair_wins_on_solvable,
            conditional_capture,
            mean_short_steps,
            median_short_steps,
            ponr_analyzed,
            median_ponr_step,
            median_ponr_fraction,
            seconds: secs,
        });
    }

    let report = AtlasReport {
        seed_start,
        seed_end,
        max_states,
        ponr_samples,
        win_loss_games,
        scored_games,
    };
    let json = serde_json::to_string_pretty(&report).expect("serialize atlas");
    if let Some(path) = out_path {
        std::fs::write(&path, &json).expect("write atlas");
        eprintln!("Wrote atlas to {}", path.display());
    } else {
        println!("{json}");
    }
}
