//! Paired Thoughtful vs. Fair-Play ("Information Gap") benchmark.
//!
//! For each requested preset and contiguous seed range, evaluates:
//! - Thoughtful solvability (`solve`) — upper bound on win rate
//! - L0 (`FairPlayPolicy::Heuristic`) — fast non-peeking heuristic playout
//! - L1 (`FairPlayPolicy::Pimc`) — determinized PIMC resampling all face-down cards
//! - L2 (`FairPlayPolicy::BeliefPimc`) — belief-aware PIMC with revealed-card tracking
//!   and information-gain tie-breaking
//!
//! Outputs exact counts, conservative 95% Wilson CIs, conditional capture rates
//! (`% of thoughtfully winnable deals won without peeking`), and per-seed records as JSON.
//!
//! Usage:
//!   cargo run --release -p dealbreaker --features parallel --example info_gap_bench -- \
//!     --games klondike,klondike-draw3,canfield,yukon,easthaven,spider-1suit,pyramid,tripeaks \
//!     --seeds 1..=200 --policies l0,l1,l2 --out info_gap_results.json

use std::collections::HashSet;
use std::time::Instant;

use dealbreaker::{
    play_fair, presets, solve, FairPlayOptions, FairPlayPolicy, Game, HintOptions, Outcome,
    SolveOptions,
};
use rayon::prelude::*;
use serde::Serialize;

const DEFAULT_GAMES: &[&str] = &[
    "klondike",
    "klondike-draw3",
    "canfield",
    "easthaven",
    "yukon",
    "spider-1suit",
    "spider-2suit",
    "spiderette",
    "pyramid",
    "tripeaks",
];

#[derive(Serialize)]
struct BenchmarkReport {
    seed_start: u64,
    seed_end: u64,
    solve_max_states: u64,
    pimc_samples: u32,
    pimc_max_states: u64,
    policies: Vec<String>,
    games: Vec<GameSummary>,
}

#[derive(Serialize)]
struct WilsonInterval {
    lo: f64,
    hi: f64,
}

#[derive(Serialize)]
struct PolicySummary {
    wins: usize,
    total: usize,
    win_rate: WilsonInterval,
    /// Wins on deals proven thoughtfully solvable.
    wins_on_solvable: usize,
    solvable_total: usize,
    /// Conditional capture rate: `% of thoughtfully solvable deals won without peeking`.
    conditional_capture: Option<WilsonInterval>,
    avg_steps_on_win: f64,
}

#[derive(Serialize)]
struct GameSummary {
    game: String,
    deals: usize,
    solved: usize,
    unsolvable: usize,
    unknown: usize,
    /// Conservative 95% Wilson CI: `[wilson_lo(solved, n), wilson_hi(solved + unknown, n)]`.
    thoughtful_winnability: WilsonInterval,
    seconds: f64,
    l0: Option<PolicySummary>,
    l1: Option<PolicySummary>,
    l2: Option<PolicySummary>,
    per_seed: Vec<SeedRecord>,
}

struct DealOutcome {
    seed: u64,
    thoughtful: &'static str,
    l0: Option<(bool, usize)>,
    l1: Option<(bool, usize)>,
    l2: Option<(bool, usize)>,
}

#[derive(Serialize)]
struct SeedRecord {
    seed: u64,
    thoughtful: &'static str,
    l0_won: Option<bool>,
    l1_won: Option<bool>,
    l2_won: Option<bool>,
}

/// 95% Wilson score interval `(lo, hi)` for `k` successes out of `n` trials.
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

fn conservative_wilson(wins: usize, unknown: usize, n: usize) -> WilsonInterval {
    let (lo, _) = wilson_95(wins, n);
    let (_, hi) = wilson_95(wins + unknown, n);
    WilsonInterval { lo, hi }
}

fn summarize_policy(
    records: &[(bool, Option<(bool, usize)>)],
    solvable_total: usize,
) -> PolicySummary {
    let total = records.len();
    let mut wins = 0usize;
    let mut wins_on_solvable = 0usize;
    let mut win_steps = 0usize;
    for &(is_solvable, res) in records {
        if let Some((won, steps)) = res {
            if won {
                wins += 1;
                win_steps += steps;
                if is_solvable {
                    wins_on_solvable += 1;
                }
            }
        }
    }
    let (lo, hi) = wilson_95(wins, total);
    let conditional_capture = (solvable_total > 0).then(|| {
        let (clo, chi) = wilson_95(wins_on_solvable, solvable_total);
        WilsonInterval { lo: clo, hi: chi }
    });
    PolicySummary {
        wins,
        total,
        win_rate: WilsonInterval { lo, hi },
        wins_on_solvable,
        solvable_total,
        conditional_capture,
        avg_steps_on_win: if wins > 0 {
            win_steps as f64 / wins as f64
        } else {
            0.0
        },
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut games: Vec<String> = DEFAULT_GAMES.iter().map(|s| s.to_string()).collect();
    let mut seed_start = 1u64;
    let mut seed_end = 100u64;
    let mut solve_max_states = 500_000u64;
    let mut pimc_samples = 8u32;
    let mut pimc_max_states = 15_000u64;
    let mut policies: HashSet<String> = ["l0", "l1", "l2"].iter().map(|s| s.to_string()).collect();
    let mut out_path: Option<String> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--games" => {
                i += 1;
                games = args[i]
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            "--seeds" => {
                i += 1;
                let (lo, hi) = parse_range(&args[i]);
                seed_start = lo;
                seed_end = hi;
            }
            "--solve-budget" => {
                i += 1;
                solve_max_states = args[i].parse().expect("solve budget");
            }
            "--pimc-samples" => {
                i += 1;
                pimc_samples = args[i].parse().expect("pimc samples");
            }
            "--pimc-budget" => {
                i += 1;
                pimc_max_states = args[i].parse().expect("pimc budget");
            }
            "--policies" => {
                i += 1;
                policies = args[i]
                    .split(',')
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            "--out" => {
                i += 1;
                out_path = Some(args[i].clone());
            }
            other => {
                eprintln!("Unknown arg: {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    let run_l0 = policies.contains("l0");
    let run_l1 = policies.contains("l1");
    let run_l2 = policies.contains("l2");

    let solve_opts = SolveOptions::default()
        .max_states(solve_max_states)
        .shorten(false);
    let pimc_hint = HintOptions::default()
        .samples(pimc_samples)
        .solve(
            SolveOptions::default()
                .max_states(pimc_max_states)
                .shorten(false),
        )
        .max_candidates(8);

    eprintln!(
        "Running info_gap_bench on {} games, seeds {}..={} (solve={}, pimc={}x{}, policies={:?})",
        games.len(),
        seed_start,
        seed_end,
        solve_max_states,
        pimc_samples,
        pimc_max_states,
        policies
    );

    let mut summaries = Vec::new();
    for game_id in &games {
        let Some(rules) = presets::preset(game_id) else {
            eprintln!("Unknown preset: {game_id}");
            std::process::exit(2);
        };
        let game = Game::new(rules).expect("valid preset");
        let t0 = Instant::now();
        let seeds: Vec<u64> = (seed_start..=seed_end).collect();

        let rows: Vec<DealOutcome> = seeds
            .par_iter()
            .map(|&seed| {
                let state = game.deal(seed);
                let res = solve(&game, &state, &solve_opts);
                let thoughtful = match res.outcome {
                    Outcome::Solved(_) => "solved",
                    Outcome::Unsolvable => "unsolvable",
                    Outcome::GaveUp => "unknown",
                };
                let l0 = run_l0.then(|| {
                    let r = play_fair(
                        &game,
                        &state,
                        &FairPlayOptions::default()
                            .policy(FairPlayPolicy::Heuristic)
                            .seed(seed),
                    );
                    (r.won, r.steps)
                });
                let l1 = run_l1.then(|| {
                    let r = play_fair(
                        &game,
                        &state,
                        &FairPlayOptions::default()
                            .policy(FairPlayPolicy::Pimc)
                            .hint(pimc_hint.clone())
                            .seed(seed),
                    );
                    (r.won, r.steps)
                });
                let l2 = run_l2.then(|| {
                    let r = play_fair(
                        &game,
                        &state,
                        &FairPlayOptions::default()
                            .policy(FairPlayPolicy::BeliefPimc)
                            .hint(pimc_hint.clone())
                            .seed(seed),
                    );
                    (r.won, r.steps)
                });
                DealOutcome {
                    seed,
                    thoughtful,
                    l0,
                    l1,
                    l2,
                }
            })
            .collect();

        let secs = t0.elapsed().as_secs_f64();
        let deals = rows.len();
        let solved = rows.iter().filter(|r| r.thoughtful == "solved").count();
        let unsolvable = rows.iter().filter(|r| r.thoughtful == "unsolvable").count();
        let unknown = rows.iter().filter(|r| r.thoughtful == "unknown").count();
        let thoughtful_winnability = conservative_wilson(solved, unknown, deals);

        let l0 = run_l0.then(|| {
            let pairs: Vec<_> = rows
                .iter()
                .map(|r| (r.thoughtful == "solved", r.l0))
                .collect();
            summarize_policy(&pairs, solved)
        });
        let l1 = run_l1.then(|| {
            let pairs: Vec<_> = rows
                .iter()
                .map(|r| (r.thoughtful == "solved", r.l1))
                .collect();
            summarize_policy(&pairs, solved)
        });
        let l2 = run_l2.then(|| {
            let pairs: Vec<_> = rows
                .iter()
                .map(|r| (r.thoughtful == "solved", r.l2))
                .collect();
            summarize_policy(&pairs, solved)
        });

        eprintln!(
            "{game_id:16} | solved={solved:4} uns={unsolvable:4} unk={unknown:3} [{:5.1}%, {:5.1}%] | L0={:5} L1={:5} L2={:5} | {secs:.1}s",
            thoughtful_winnability.lo * 100.0,
            thoughtful_winnability.hi * 100.0,
            l0.as_ref().map(|p| format!("{:.1}%", p.wins as f64 * 100.0 / deals as f64)).unwrap_or_else(|| "-".into()),
            l1.as_ref().map(|p| format!("{:.1}%", p.wins as f64 * 100.0 / deals as f64)).unwrap_or_else(|| "-".into()),
            l2.as_ref().map(|p| format!("{:.1}%", p.wins as f64 * 100.0 / deals as f64)).unwrap_or_else(|| "-".into()),
        );

        let per_seed = rows
            .into_iter()
            .map(|r| SeedRecord {
                seed: r.seed,
                thoughtful: r.thoughtful,
                l0_won: r.l0.map(|x| x.0),
                l1_won: r.l1.map(|x| x.0),
                l2_won: r.l2.map(|x| x.0),
            })
            .collect();

        summaries.push(GameSummary {
            game: game_id.clone(),
            deals,
            solved,
            unsolvable,
            unknown,
            thoughtful_winnability,
            seconds: secs,
            l0,
            l1,
            l2,
            per_seed,
        });
    }

    let mut policy_list: Vec<String> = policies.into_iter().collect();
    policy_list.sort();
    let report = BenchmarkReport {
        seed_start,
        seed_end,
        solve_max_states,
        pimc_samples,
        pimc_max_states,
        policies: policy_list,
        games: summaries,
    };

    let json = serde_json::to_string_pretty(&report).expect("serialize report");
    if let Some(path) = out_path {
        std::fs::write(&path, &json).expect("write report");
        eprintln!("Wrote report to {path}");
    } else {
        println!("{json}");
    }
}
