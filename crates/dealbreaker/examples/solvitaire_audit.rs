//! Seed-for-seed cross-verification and open-CI tightening harness (Phase 4).
//!
//! Deals reproducible `mt19937`, `microsoft`, or native `dealbreaker` seeds, solves each deal
//! (optionally using `solve_with_relaxation` to prove Draw-k / limited-redeal deals unsolvable),
//! records exact provenance (rule JSON hash, RNG, seed range, solver options), computes
//! conservative 95% Wilson CIs, and optionally cross-checks seed-for-seed against an external
//! solver CSV (reporting any Solved-vs-Unsolvable contradictions with replayable winning lines).
//!
//! Usage:
//!   cargo run --release -p dealbreaker --features parallel --example solvitaire_audit -- \
//!     --game klondike-draw3 --rng mt19937 --seeds 1..=1000 --max-states 500000 --relaxation \
//!     --out audit_klondike3.json

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use dealbreaker::{
    microsoft_deal, mt19937_deal, presets, solve, solve_with_relaxation, Game, Outcome, Rules,
    SolveOptions,
};
use rayon::prelude::*;
use serde::Serialize;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum RngKind {
    Mt19937,
    Dealbreaker,
    Microsoft,
}

impl RngKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Mt19937 => "mt19937",
            Self::Dealbreaker => "dealbreaker",
            Self::Microsoft => "microsoft",
        }
    }
}

#[derive(Serialize)]
struct WilsonInterval {
    lo: f64,
    hi: f64,
}

#[derive(Serialize)]
struct AuditReport {
    game: String,
    rule_fnv64: String,
    rng: &'static str,
    seed_start: u64,
    seed_end: u64,
    max_states: u64,
    relaxation: bool,
    deals: usize,
    solved: usize,
    unsolvable: usize,
    unknown: usize,
    /// Conservative 95% Wilson CI: `[wilson_lo(solved, n), wilson_hi(solved + unknown, n)]`.
    winnability_ci95: WilsonInterval,
    /// 95% Wilson CI for proven unsolvable fraction.
    unsolvable_ci95: WilsonInterval,
    mean_states: f64,
    seconds: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    comparison: Option<ComparisonSummary>,
    per_seed: Vec<SeedOutcome>,
}

#[derive(Serialize)]
struct SeedOutcome {
    seed: u64,
    outcome: &'static str,
    states: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    steps: Option<usize>,
}

#[derive(Serialize)]
struct Contradiction {
    seed: u64,
    dealbreaker: &'static str,
    external: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    winning_steps: Option<Vec<String>>,
}

#[derive(Serialize)]
struct ComparisonSummary {
    external_file: String,
    compared: usize,
    both_solved: usize,
    both_unsolvable: usize,
    both_unknown: usize,
    db_solved_ext_unknown: usize,
    db_unsolvable_ext_unknown: usize,
    db_unknown_ext_solved: usize,
    db_unknown_ext_unsolvable: usize,
    contradictions: Vec<Contradiction>,
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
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

fn load_rules(spec: &str) -> Rules {
    if let Some(r) = presets::preset(spec) {
        return r;
    }
    let raw = std::fs::read_to_string(spec)
        .unwrap_or_else(|e| panic!("unknown preset or unreadable rule file {spec:?}: {e}"));
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("invalid rule JSON {spec:?}: {e}"))
}

fn normalize_external_outcome(raw: &str) -> &'static str {
    let s = raw.trim().to_ascii_lowercase();
    match s.as_str() {
        "solved" | "solvable" | "win" | "won" | "true" | "1" => "solved",
        "unsolvable" | "unwinnable" | "loss" | "lost" | "false" | "0" => "unsolvable",
        _ => "unknown",
    }
}

fn load_external_csv(path: &PathBuf) -> HashMap<u64, String> {
    let text = std::fs::read_to_string(path).expect("read external CSV");
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split(',');
        let Some(first) = parts.next() else {
            continue;
        };
        let Ok(seed) = first.trim().parse::<u64>() else {
            continue; // skip header row
        };
        if let Some(second) = parts.next() {
            map.insert(seed, second.trim().to_string());
        }
    }
    map
}

struct RawResult {
    seed: u64,
    outcome: &'static str,
    states: u64,
    steps: Option<usize>,
    winning_steps: Option<Vec<String>>,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut game_spec = String::from("klondike");
    let mut rng_kind = RngKind::Mt19937;
    let mut seed_start = 1u64;
    let mut seed_end = 1000u64;
    let mut max_states = 500_000u64;
    let mut relaxation = false;
    let mut compare_csv: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--game" => {
                i += 1;
                game_spec = args[i].clone();
            }
            "--rng" => {
                i += 1;
                rng_kind = match args[i].as_str() {
                    "mt19937" => RngKind::Mt19937,
                    "dealbreaker" => RngKind::Dealbreaker,
                    "microsoft" => RngKind::Microsoft,
                    other => {
                        panic!("unknown --rng {other:?} (expected mt19937|dealbreaker|microsoft)")
                    }
                };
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
            "--relaxation" => {
                relaxation = true;
            }
            "--compare-csv" => {
                i += 1;
                compare_csv = Some(PathBuf::from(&args[i]));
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

    let rules = load_rules(&game_spec);
    let game_label = if presets::preset(&game_spec).is_some() {
        game_spec.clone()
    } else {
        rules.name.clone()
    };
    let rule_json = serde_json::to_vec(&rules).expect("serialize rules");
    let rule_fnv64 = format!("{:016x}", fnv1a_64(&rule_json));
    let game = Game::new(rules).expect("valid rules");
    let external = compare_csv.as_ref().map(load_external_csv);
    let capture_contradiction_traces = external.is_some();

    let opts = SolveOptions::default()
        .max_states(max_states)
        .shorten(false);

    let seeds: Vec<u64> = (seed_start..=seed_end).collect();
    let t0 = Instant::now();

    let raw: Vec<RawResult> = seeds
        .par_iter()
        .map(|&seed| {
            let state = match rng_kind {
                RngKind::Mt19937 => {
                    let deck = mt19937_deal(seed as u32);
                    game.deal_ordered(&deck)
                        .expect("mt19937_deal requires standard 52-card pack")
                }
                RngKind::Microsoft => {
                    let deck = microsoft_deal(seed as u32);
                    game.deal_ordered(&deck)
                        .expect("microsoft_deal requires standard 52-card pack")
                }
                RngKind::Dealbreaker => game.deal(seed),
            };
            let res = if relaxation {
                solve_with_relaxation(&game, &state, &opts)
            } else {
                solve(&game, &state, &opts)
            };
            match res.outcome {
                Outcome::Solved(moves) => {
                    let need_trace = capture_contradiction_traces
                        && external
                            .as_ref()
                            .and_then(|m| m.get(&seed))
                            .is_some_and(|v| normalize_external_outcome(v) == "unsolvable");
                    let winning_steps = need_trace.then(|| {
                        game.steps(&state, &moves)
                            .into_iter()
                            .map(|st| st.to_string())
                            .collect()
                    });
                    RawResult {
                        seed,
                        outcome: "solved",
                        states: res.states,
                        steps: Some(moves.len()),
                        winning_steps,
                    }
                }
                Outcome::Unsolvable => RawResult {
                    seed,
                    outcome: "unsolvable",
                    states: res.states,
                    steps: None,
                    winning_steps: None,
                },
                Outcome::GaveUp => RawResult {
                    seed,
                    outcome: "unknown",
                    states: res.states,
                    steps: None,
                    winning_steps: None,
                },
            }
        })
        .collect();

    let secs = t0.elapsed().as_secs_f64();
    let deals = raw.len();
    let solved = raw.iter().filter(|r| r.outcome == "solved").count();
    let unsolvable = raw.iter().filter(|r| r.outcome == "unsolvable").count();
    let unknown = raw.iter().filter(|r| r.outcome == "unknown").count();
    let total_states: u64 = raw.iter().map(|r| r.states).sum();
    let (wlo, _) = wilson_95(solved, deals);
    let (_, whi) = wilson_95(solved + unknown, deals);
    let (ulo, uhi) = wilson_95(unsolvable, deals);

    let comparison = external.map(|ext_map| {
        let mut cmp = ComparisonSummary {
            external_file: compare_csv
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            compared: 0,
            both_solved: 0,
            both_unsolvable: 0,
            both_unknown: 0,
            db_solved_ext_unknown: 0,
            db_unsolvable_ext_unknown: 0,
            db_unknown_ext_solved: 0,
            db_unknown_ext_unsolvable: 0,
            contradictions: Vec::new(),
        };
        for r in &raw {
            let Some(ext_raw) = ext_map.get(&r.seed) else {
                continue;
            };
            cmp.compared += 1;
            let ext = normalize_external_outcome(ext_raw);
            match (r.outcome, ext) {
                ("solved", "solved") => cmp.both_solved += 1,
                ("unsolvable", "unsolvable") => cmp.both_unsolvable += 1,
                ("unknown", "unknown") => cmp.both_unknown += 1,
                ("solved", "unknown") => cmp.db_solved_ext_unknown += 1,
                ("unsolvable", "unknown") => cmp.db_unsolvable_ext_unknown += 1,
                ("unknown", "solved") => cmp.db_unknown_ext_solved += 1,
                ("unknown", "unsolvable") => cmp.db_unknown_ext_unsolvable += 1,
                ("solved", "unsolvable") | ("unsolvable", "solved") => {
                    cmp.contradictions.push(Contradiction {
                        seed: r.seed,
                        dealbreaker: r.outcome,
                        external: ext_raw.clone(),
                        winning_steps: r.winning_steps.clone(),
                    });
                }
                _ => {}
            }
        }
        cmp
    });

    eprintln!(
        "{:20} ({}, N={}) | solved={:5} uns={:5} unk={:4} | CI95=[{:5.2}%, {:5.2}%] | {:.1}s ({:.4}s/deal)",
        game_spec,
        rng_kind.as_str(),
        deals,
        solved,
        unsolvable,
        unknown,
        wlo * 100.0,
        whi * 100.0,
        secs,
        secs / deals.max(1) as f64
    );
    if let Some(ref c) = comparison {
        eprintln!(
            "  Audit vs {}: compared={} agree={} db_resolved_ext_unk={} contradictions={}",
            c.external_file,
            c.compared,
            c.both_solved + c.both_unsolvable + c.both_unknown,
            c.db_solved_ext_unknown + c.db_unsolvable_ext_unknown,
            c.contradictions.len()
        );
    }

    let per_seed = raw
        .into_iter()
        .map(|r| SeedOutcome {
            seed: r.seed,
            outcome: r.outcome,
            states: r.states,
            steps: r.steps,
        })
        .collect();

    let report = AuditReport {
        game: game_label,
        rule_fnv64,
        rng: rng_kind.as_str(),
        seed_start,
        seed_end,
        max_states,
        relaxation,
        deals,
        solved,
        unsolvable,
        unknown,
        winnability_ci95: WilsonInterval { lo: wlo, hi: whi },
        unsolvable_ci95: WilsonInterval { lo: ulo, hi: uhi },
        mean_states: total_states as f64 / deals.max(1) as f64,
        seconds: secs,
        comparison,
        per_seed,
    };

    let json = serde_json::to_string_pretty(&report).expect("serialize audit report");
    if let Some(path) = out_path {
        std::fs::write(&path, &json).expect("write audit report");
    } else {
        println!("{json}");
    }
}
