//! Phase 3C: Automated Rule-Lattice Phase-Transition Sweeper with Monotonicity Propagation.
//!
//! Exploits strict rule partial orders (`A <= B` means every legal move in `A` is legal in `B`)
//! to sweep multi-parameter rule lattices at a fraction of brute-force compute:
//! - If `A` is `Solved` on seed `s`, every `B >= A` is immediately deduced `Solved`.
//! - If `B` is `Unsolvable` on seed `s`, every `A <= B` is immediately deduced `Unsolvable`.
//!
//! Sweeps three rule lattices:
//! 1. FreeCell / Baker's Game: `cells (0..=4) x build (Suit, Alt) x empty (None, Kings, Any)` (30 nodes)
//! 2. Klondike: `draw (1, 3) x redeals (0, 2, inf) x empty (None, Kings, Any) x build (Alt, Any)` (36 nodes)
//! 3. Spider: `suits (1, 2, 4) x empty_deal_restriction (allow_empty, require_non_empty)` (6 nodes)
//!
//! Usage:
//!   cargo run --release -p dealbreaker --features parallel --example lattice_sweep -- \
//!     --seeds 1..=200 --max-states 200000 --out lattice_sweep.json

use std::path::PathBuf;
use std::time::Instant;

use dealbreaker::{
    play_fair, presets, solve_with_relaxation, BuildBy, Dir, EmptyRule, FairPlayOptions,
    FairPlayPolicy, Game, Outcome, Rules, SolveOptions,
};
use rayon::prelude::*;
use serde::Serialize;

#[derive(Serialize)]
struct LatticeReport {
    seed_start: u64,
    seed_end: u64,
    max_states: u64,
    lattices: Vec<LatticeSummary>,
}

#[derive(Serialize)]
struct WilsonInterval {
    lo: f64,
    hi: f64,
}

#[derive(Serialize)]
struct LatticeSummary {
    name: String,
    nodes_count: usize,
    deals_per_node: usize,
    total_evaluations: usize,
    direct_solves: usize,
    deduced_solved: usize,
    deduced_unsolvable: usize,
    compute_saved_pct: f64,
    seconds: f64,
    points: Vec<LatticePointResult>,
}

#[derive(Serialize)]
struct LatticePointResult {
    label: String,
    params: serde_json::Value,
    solved: usize,
    unsolvable: usize,
    unknown: usize,
    deduced_solved: usize,
    deduced_unsolvable: usize,
    winnability_ci95: WilsonInterval,
    fair_win_rate: f64,
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum CellStatus {
    Pending,
    Solved,
    Unsolvable,
    Unknown,
}

struct LatticeNode {
    label: String,
    params: serde_json::Value,
    game: Game,
    /// Indices of strictly stronger/looser nodes (`B >= self`).
    looser: Vec<usize>,
    /// Indices of strictly weaker/tighter nodes (`A <= self`).
    tighter: Vec<usize>,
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

/// Evaluate all nodes in a monotonic lattice over `seeds` using parallel per-seed propagation.
/// Order `eval_order` should visit middle/fast nodes first to maximize deductions.
fn run_lattice(
    name: &str,
    nodes: &[LatticeNode],
    eval_order: &[usize],
    seeds: &[u64],
    opts: &SolveOptions,
    use_relaxation: bool,
) -> LatticeSummary {
    let t0 = Instant::now();
    let k = nodes.len();

    struct PerSeed {
        status: Vec<CellStatus>,
        deduced_sol: Vec<bool>,
        deduced_uns: Vec<bool>,
        fair_won: Vec<bool>,
    }

    let seed_rows: Vec<PerSeed> = seeds
        .par_iter()
        .map(|&seed| {
            let mut status = vec![CellStatus::Pending; k];
            let mut deduced_sol = vec![false; k];
            let mut deduced_uns = vec![false; k];
            let mut fair_won = vec![false; k];

            // Note: all nodes in a lattice share the exact same pack & opening deal layout.
            for &ni in eval_order {
                let g = &nodes[ni].game;
                let s = g.deal(seed);
                // Always measure L0 fair-play forgivingness directly (fast, ~0.1ms).
                fair_won[ni] = play_fair(
                    g,
                    &s,
                    &FairPlayOptions::default()
                        .policy(FairPlayPolicy::Heuristic)
                        .seed(seed),
                )
                .won;

                if status[ni] != CellStatus::Pending {
                    continue;
                }
                let res = if use_relaxation {
                    solve_with_relaxation(g, &s, opts)
                } else {
                    dealbreaker::solve(g, &s, opts)
                };
                match res.outcome {
                    Outcome::Solved(_) => {
                        status[ni] = CellStatus::Solved;
                        for &hi in &nodes[ni].looser {
                            if status[hi] == CellStatus::Pending {
                                status[hi] = CellStatus::Solved;
                                deduced_sol[hi] = true;
                            }
                        }
                    }
                    Outcome::Unsolvable => {
                        status[ni] = CellStatus::Unsolvable;
                        for &lo in &nodes[ni].tighter {
                            if status[lo] == CellStatus::Pending {
                                status[lo] = CellStatus::Unsolvable;
                                deduced_uns[lo] = true;
                            }
                        }
                    }
                    Outcome::GaveUp => {
                        status[ni] = CellStatus::Unknown;
                    }
                }
            }
            PerSeed {
                status,
                deduced_sol,
                deduced_uns,
                fair_won,
            }
        })
        .collect();

    let secs = t0.elapsed().as_secs_f64();
    let n_deals = seeds.len();
    let mut points = Vec::with_capacity(k);
    let mut total_ded_sol = 0usize;
    let mut total_ded_uns = 0usize;

    for (ni, node) in nodes.iter().enumerate() {
        let mut solved = 0usize;
        let mut unsolvable = 0usize;
        let mut unknown = 0usize;
        let mut ded_sol = 0usize;
        let mut ded_uns = 0usize;
        let mut fair = 0usize;
        for row in &seed_rows {
            match row.status[ni] {
                CellStatus::Solved => solved += 1,
                CellStatus::Unsolvable => unsolvable += 1,
                CellStatus::Unknown | CellStatus::Pending => unknown += 1,
            }
            if row.deduced_sol[ni] {
                ded_sol += 1;
            }
            if row.deduced_uns[ni] {
                ded_uns += 1;
            }
            if row.fair_won[ni] {
                fair += 1;
            }
        }
        total_ded_sol += ded_sol;
        total_ded_uns += ded_uns;
        let (wlo, _) = wilson_95(solved, n_deals);
        let (_, whi) = wilson_95(solved + unknown, n_deals);
        points.push(LatticePointResult {
            label: node.label.clone(),
            params: node.params.clone(),
            solved,
            unsolvable,
            unknown,
            deduced_solved: ded_sol,
            deduced_unsolvable: ded_uns,
            winnability_ci95: WilsonInterval { lo: wlo, hi: whi },
            fair_win_rate: fair as f64 / n_deals.max(1) as f64,
        });
    }

    let total_evals = k * n_deals;
    let deduced = total_ded_sol + total_ded_uns;
    let direct_solves = total_evals.saturating_sub(deduced);
    let compute_saved_pct = deduced as f64 * 100.0 / total_evals.max(1) as f64;
    eprintln!(
        "Lattice {:20} | {} nodes x {} seeds = {} evals | deduced={} ({:.1}% saved: {} sol, {} uns) | {:.1}s",
        name, k, n_deals, total_evals, deduced, compute_saved_pct, total_ded_sol, total_ded_uns, secs
    );

    LatticeSummary {
        name: name.to_string(),
        nodes_count: k,
        deals_per_node: n_deals,
        total_evaluations: total_evals,
        direct_solves,
        deduced_solved: total_ded_sol,
        deduced_unsolvable: total_ded_uns,
        compute_saved_pct,
        seconds: secs,
        points,
    }
}

fn build_freecell_lattice() -> (Vec<LatticeNode>, Vec<usize>) {
    let base = presets::freecell();
    // cells: 0..=4 (5), build: Suit=0 < Alt=1 (2), empty: None=0 < Kings=1 < Any=2 (3) => 30 nodes
    let mut coords: Vec<(u16, u8, u8)> = Vec::new();
    let mut nodes: Vec<LatticeNode> = Vec::new();

    for cells in 0..=4u16 {
        for build_idx in 0..2u8 {
            for empty_idx in 0..3u8 {
                let mut r: Rules = base.clone();
                if cells == 0 {
                    r.groups.retain(|g| g.name != "cell");
                } else {
                    for g in &mut r.groups {
                        if g.name == "cell" {
                            g.count = cells;
                        }
                    }
                }
                for g in &mut r.groups {
                    if g.name == "tableau" {
                        g.build = Some(dealbreaker::Build::new(
                            if build_idx == 0 {
                                BuildBy::Suit
                            } else {
                                BuildBy::Alternate
                            },
                            Dir::Down,
                        ));
                        g.empty = Some(match empty_idx {
                            0 => EmptyRule::None,
                            1 => EmptyRule::Rank(13),
                            _ => EmptyRule::Any,
                        });
                    }
                }
                let b_str = if build_idx == 0 { "suit" } else { "alt" };
                let e_str = match empty_idx {
                    0 => "none",
                    1 => "king",
                    _ => "any",
                };
                let label = format!("fc-c{cells}-{b_str}-{e_str}");
                r.name = label.clone();
                let game = Game::new(r).expect("valid freecell lattice rule");
                coords.push((cells, build_idx, empty_idx));
                nodes.push(LatticeNode {
                    label,
                    params: serde_json::json!({
                        "cells": cells,
                        "build": b_str,
                        "empty": e_str,
                    }),
                    game,
                    looser: Vec::new(),
                    tighter: Vec::new(),
                });
            }
        }
    }

    for i in 0..nodes.len() {
        let (ci, bi, ei) = coords[i];
        for (j, &(cj, bj, ej)) in coords.iter().enumerate() {
            if i == j {
                continue;
            }
            if ci <= cj && bi <= bj && ei <= ej {
                nodes[i].looser.push(j);
            }
            if ci >= cj && bi >= bj && ei >= ej {
                nodes[i].tighter.push(j);
            }
        }
    }

    // Evaluate middle-difficulty nodes first (cells=2, then 1,3, then 0,4) to maximize propagation!
    let mut order: Vec<usize> = (0..nodes.len()).collect();
    order.sort_by_key(|&i| {
        let (c, b, e) = coords[i];
        let c_dist = (c as i32 - 2).abs();
        (c_dist, (e as i32 - 1).abs(), b)
    });
    (nodes, order)
}

fn build_klondike_lattice() -> (Vec<LatticeNode>, Vec<usize>) {
    let base = presets::klondike1();
    // draw: 3 (tight=0) < 1 (loose=1)
    // redeals: 0 (1-pass, tight=0) < 2 (3-pass, mid=1) < inf (unlimited, loose=2)
    // empty: None=0 < Kings=1 < Any=2
    // build: Alternate=0 < Any=1
    // Total = 2 * 3 * 3 * 2 = 36 nodes
    let mut coords: Vec<(u8, u8, u8, u8)> = Vec::new();
    let mut nodes: Vec<LatticeNode> = Vec::new();

    for draw_idx in 0..2u8 {
        for red_idx in 0..3u8 {
            for empty_idx in 0..3u8 {
                for build_idx in 0..2u8 {
                    let mut r: Rules = base.clone();
                    if let Some(ref mut st) = r.stock {
                        st.count = if draw_idx == 0 { 3 } else { 1 };
                        match red_idx {
                            0 => {
                                st.unlimited_redeals = false;
                                st.redeals = 0;
                            }
                            1 => {
                                st.unlimited_redeals = false;
                                st.redeals = 2;
                            }
                            _ => {
                                st.unlimited_redeals = true;
                                st.redeals = 0;
                            }
                        }
                    }
                    for g in &mut r.groups {
                        if g.name == "tableau" {
                            g.build = Some(dealbreaker::Build::new(
                                if build_idx == 0 {
                                    BuildBy::Alternate
                                } else {
                                    BuildBy::Any
                                },
                                Dir::Down,
                            ));
                            g.empty = Some(match empty_idx {
                                0 => EmptyRule::None,
                                1 => EmptyRule::Rank(13),
                                _ => EmptyRule::Any,
                            });
                        }
                    }
                    let d_str = if draw_idx == 0 { "d3" } else { "d1" };
                    let r_str = match red_idx {
                        0 => "1pass",
                        1 => "3pass",
                        _ => "unlim",
                    };
                    let e_str = match empty_idx {
                        0 => "none",
                        1 => "king",
                        _ => "any",
                    };
                    let b_str = if build_idx == 0 { "alt" } else { "any" };
                    let label = format!("kl-{d_str}-{r_str}-{e_str}-{b_str}");
                    r.name = label.clone();
                    let game = Game::new(r).expect("valid klondike lattice rule");
                    coords.push((draw_idx, red_idx, empty_idx, build_idx));
                    nodes.push(LatticeNode {
                        label,
                        params: serde_json::json!({
                            "draw": if draw_idx == 0 { 3 } else { 1 },
                            "passes": r_str,
                            "empty": e_str,
                            "build": b_str,
                        }),
                        game,
                        looser: Vec::new(),
                        tighter: Vec::new(),
                    });
                }
            }
        }
    }

    for i in 0..nodes.len() {
        let (di, ri, ei, bi) = coords[i];
        for (j, &(dj, rj, ej, bj)) in coords.iter().enumerate() {
            if i == j {
                continue;
            }
            if di <= dj && ri <= rj && ei <= ej && bi <= bj {
                nodes[i].looser.push(j);
            }
            if di >= dj && ri >= rj && ei >= ej && bi >= bj {
                nodes[i].tighter.push(j);
            }
        }
    }

    // Visit fastest/most informative middle nodes first (e.g., empty=none deadlock nodes + d1 unlim).
    let mut order: Vec<usize> = (0..nodes.len()).collect();
    order.sort_by_key(|&i| {
        let (d, r, e, b) = coords[i];
        // Evaluate d1+unlim+king+alt and empty=none early to prune large cones!
        let mid_score = (r as i32 - 1).abs() + (e as i32 - 1).abs();
        (mid_score, 1 - d, b)
    });
    (nodes, order)
}

fn build_spider_lattice() -> (Vec<LatticeNode>, Vec<usize>) {
    // Only monotonic along `empty_deal_restriction` for a fixed suit count (different suit counts
    // have different decks, so only link same-suit pairs!).
    let mut nodes: Vec<LatticeNode> = Vec::new();
    for &suits in &[1u8, 2, 4] {
        let base = match suits {
            1 => presets::spider(1),
            2 => presets::spider(2),
            _ => presets::spider(4),
        };
        for allow_empty_idx in 0..2u8 {
            let mut r = base.clone();
            if let Some(ref mut st) = r.stock {
                if allow_empty_idx == 1 {
                    st.can_deal_if = None;
                }
            }
            let r_str = if allow_empty_idx == 0 {
                "no_empty_deal"
            } else {
                "allow_empty_deal"
            };
            let label = format!("spider-{suits}suit-{r_str}");
            r.name = label.clone();
            let game = Game::new(r).expect("valid spider lattice rule");
            nodes.push(LatticeNode {
                label,
                params: serde_json::json!({
                    "suits": suits,
                    "empty_deal": r_str,
                }),
                game,
                looser: Vec::new(),
                tighter: Vec::new(),
            });
        }
        let tight = nodes.len() - 2;
        let loose = nodes.len() - 1;
        nodes[tight].looser.push(loose);
        nodes[loose].tighter.push(tight);
    }
    let order: Vec<usize> = (0..nodes.len()).collect();
    (nodes, order)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut seed_start = 1u64;
    let mut seed_end = 150u64;
    let mut max_states = 150_000u64;
    let mut out_path: Option<PathBuf> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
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

    let seeds: Vec<u64> = (seed_start..=seed_end).collect();
    let opts = SolveOptions::default()
        .max_states(max_states)
        .shorten(false);

    let (fc_nodes, fc_order) = build_freecell_lattice();
    let fc = run_lattice(
        "freecell_bakers",
        &fc_nodes,
        &fc_order,
        &seeds,
        &opts,
        false,
    );

    let (kl_nodes, kl_order) = build_klondike_lattice();
    let kl = run_lattice("klondike", &kl_nodes, &kl_order, &seeds, &opts, true);

    let (sp_nodes, sp_order) = build_spider_lattice();
    let sp = run_lattice("spider", &sp_nodes, &sp_order, &seeds, &opts, false);

    let report = LatticeReport {
        seed_start,
        seed_end,
        max_states,
        lattices: vec![fc, kl, sp],
    };
    let json = serde_json::to_string_pretty(&report).expect("serialize lattice report");
    if let Some(path) = out_path {
        std::fs::write(&path, &json).expect("write lattice report");
        eprintln!("Wrote lattice report to {}", path.display());
    } else {
        println!("{json}");
    }
}
