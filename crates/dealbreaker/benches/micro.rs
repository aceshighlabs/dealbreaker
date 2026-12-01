//! Zero-dependency micro-benchmarks for Dealbreaker hot paths.
//!
//! Run with:
//! ```sh
//! cargo bench -p dealbreaker --bench micro --features internal-bench
//! cargo bench -p dealbreaker --bench micro --features internal-bench -- --iters 200000 --samples 11 --filter hash --json
//! ```

use std::hint::black_box;
use std::time::Instant;

use dealbreaker::game::{CompiledCond, UndoJournal};
use dealbreaker::solver::{BenchHasher, BoardArena};
use dealbreaker::{presets, Cmp, Cond, Game, Move, Rules, State, Target};
use serde::Serialize;

struct Config {
    iters: usize,
    samples: usize,
    filter: Option<String>,
    json: bool,
}

#[derive(Serialize)]
struct BenchRecord {
    name: String,
    iters: usize,
    samples: usize,
    median_ns: f64,
    mad_ns: f64,
    min_ns: f64,
    max_ns: f64,
    mops_per_sec: f64,
}

fn parse_args() -> Config {
    let mut cfg = Config {
        iters: 200_000,
        samples: 11,
        filter: None,
        json: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bench" => {}
            "--iters" => {
                cfg.iters = args
                    .next()
                    .expect("--iters requires a value")
                    .parse()
                    .expect("invalid --iters");
            }
            "--samples" => {
                cfg.samples = args
                    .next()
                    .expect("--samples requires a value")
                    .parse::<usize>()
                    .expect("invalid --samples")
                    .max(1);
            }
            "--filter" => {
                cfg.filter = Some(args.next().expect("--filter requires a value"));
            }
            "--json" => {
                cfg.json = true;
            }
            "--help" | "-h" => {
                eprintln!("Usage: micro [--iters N] [--samples K] [--filter SUBSTR] [--json]");
                std::process::exit(0);
            }
            other => {
                eprintln!("unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }
    cfg
}

fn median_sorted(sorted: &[f64]) -> f64 {
    let n = sorted.len();
    if n % 2 == 1 {
        sorted[n / 2]
    } else {
        0.5 * (sorted[n / 2 - 1] + sorted[n / 2])
    }
}

fn run_bench<F: FnMut() -> u64>(
    cfg: &Config,
    records: &mut Vec<BenchRecord>,
    name: &str,
    iters: usize,
    mut f: F,
) {
    if let Some(ref flt) = cfg.filter {
        if !name.to_lowercase().contains(&flt.to_lowercase()) {
            return;
        }
    }
    // Warmup.
    let warmup = (iters / 20).clamp(64, 5_000);
    let mut sink = 0u64;
    for _ in 0..warmup {
        sink = sink.wrapping_add(f());
    }
    black_box(sink);

    let per_sample = (iters / cfg.samples).max(1);
    let mut sample_ns = Vec::with_capacity(cfg.samples);
    for _ in 0..cfg.samples {
        let t0 = Instant::now();
        let mut acc = 0u64;
        for _ in 0..per_sample {
            acc = acc.wrapping_add(f());
        }
        let elapsed = t0.elapsed();
        black_box(acc);
        sample_ns.push(elapsed.as_secs_f64() * 1e9 / per_sample as f64);
    }
    sample_ns.sort_by(f64::total_cmp);
    let median_ns = median_sorted(&sample_ns);
    let mut abs_devs: Vec<f64> = sample_ns.iter().map(|&x| (x - median_ns).abs()).collect();
    abs_devs.sort_by(f64::total_cmp);
    let mad_ns = median_sorted(&abs_devs);
    let min_ns = sample_ns[0];
    let max_ns = *sample_ns.last().unwrap();
    let mops_per_sec = if median_ns > 0.0 {
        1e3 / median_ns
    } else {
        0.0
    };

    if !cfg.json {
        println!(
            "{:<44} {:>8.2} ± {:>6.2} ns/op (min {:>7.2}) | {:>7.2} M ops/s",
            name, median_ns, mad_ns, min_ns, mops_per_sec,
        );
    }
    records.push(BenchRecord {
        name: name.to_string(),
        iters: per_sample * cfg.samples,
        samples: cfg.samples,
        median_ns,
        mad_ns,
        min_ns,
        max_ns,
        mops_per_sec,
    });
}

fn sample_states(game: &Game, count: usize) -> Vec<State> {
    let mut out = Vec::with_capacity(count);
    let mut seed = 1u64;
    while out.len() < count {
        let mut s = game.deal(seed);
        out.push(s.clone());
        let mut moves = Vec::new();
        for step in 0..6 {
            if out.len() >= count {
                break;
            }
            moves.clear();
            game.gen_actions_into(&s, None, &mut moves);
            if moves.is_empty() {
                break;
            }
            let mv = moves[(seed as usize + step) % moves.len()];
            if game.play(&mut s, mv).is_ok() {
                out.push(s.clone());
            } else {
                break;
            }
        }
        seed += 1;
    }
    out.truncate(count);
    out
}

fn sample_move_pairs(game: &Game, count: usize) -> Vec<(State, Move)> {
    let mut out = Vec::with_capacity(count);
    let mut seed = 1u64;
    let mut moves = Vec::new();
    while out.len() < count && seed < 100 {
        let mut s = game.deal(seed);
        for step in 0..10 {
            if out.len() >= count {
                break;
            }
            moves.clear();
            game.gen_actions_into(&s, None, &mut moves);
            if let Some(&mv) = moves.get((seed as usize + step) % moves.len().max(1)) {
                out.push((s.clone(), mv));
                if game.play(&mut s, mv).is_err() {
                    break;
                }
            } else {
                break;
            }
        }
        seed += 1;
    }
    assert!(!out.is_empty(), "expected legal moves for {}", game.name());
    out
}

fn bench_gen_actions(cfg: &Config, records: &mut Vec<BenchRecord>) {
    let suite: [(&str, Rules); 4] = [
        ("klondike", presets::klondike1()),
        ("freecell", presets::freecell()),
        ("spider4", presets::spider(4)),
        ("pyramid", presets::pyramid()),
    ];
    for (label, rules) in suite {
        let game = Game::new(rules).unwrap();
        let states = sample_states(&game, 16);
        let mut buf = Vec::with_capacity(64);
        let mut idx = 0usize;
        run_bench(
            cfg,
            records,
            &format!("gen_actions/{label}"),
            cfg.iters,
            || {
                let s = &states[idx & 15];
                idx = idx.wrapping_add(1);
                buf.clear();
                game.gen_actions_into(black_box(s), None, &mut buf);
                black_box(buf.len() as u64)
            },
        );
    }
}

fn bench_play_undo(cfg: &Config, records: &mut Vec<BenchRecord>) {
    let suite: [(&str, Rules); 4] = [
        ("klondike", presets::klondike1()),
        ("freecell", presets::freecell()),
        ("spider4", presets::spider(4)),
        ("pyramid", presets::pyramid()),
    ];
    for (label, rules) in suite {
        let game = Game::new(rules).unwrap();
        let mut pairs = sample_move_pairs(&game, 16);
        let mut journal = UndoJournal::with_capacity(64);

        // Sanity check that apply+undo is an exact identity before timing.
        for (s, mv) in &mut pairs {
            let orig = s.clone();
            let mark = game.apply_recorded(s, *mv, &mut journal);
            game.undo_recorded(s, &mut journal, mark);
            assert_eq!(*s, orig, "undo must restore exact state in {label}");
        }

        let n = pairs.len();
        let mut idx = 0usize;
        run_bench(
            cfg,
            records,
            &format!("apply_undo/{label}"),
            cfg.iters,
            || {
                let (s, mv) = &mut pairs[idx % n];
                idx = idx.wrapping_add(1);
                let mark = game.apply_recorded(s, *mv, &mut journal);
                game.undo_recorded(s, &mut journal, mark);
                black_box(s.piles[0].len() as u64)
            },
        );

        let mut idx2 = 0usize;
        run_bench(
            cfg,
            records,
            &format!("play_undo/{label}"),
            cfg.iters,
            || {
                let (s, mv) = &mut pairs[idx2 % n];
                idx2 = idx2.wrapping_add(1);
                let mark = game.play_recorded(s, *mv, &mut journal).unwrap();
                game.undo_recorded(s, &mut journal, mark);
                black_box(s.piles[0].len() as u64)
            },
        );
    }
}

fn bench_board_and_hash(cfg: &Config, records: &mut Vec<BenchRecord>) {
    let suite: [(&str, Rules); 4] = [
        ("klondike", presets::klondike1()),
        ("freecell", presets::freecell()),
        ("spider4", presets::spider(4)),
        ("pyramid", presets::pyramid()),
    ];
    for (label, rules) in suite {
        let game = Game::new(rules).unwrap();
        let states = sample_states(&game, 16);

        let mut arena = BoardArena::with_capacity(game.num_piles(), 16, 60);
        let mut restored = states[0].clone();
        let mut idx = 0usize;
        run_bench(
            cfg,
            records,
            &format!("board_arena_push_restore/{label}"),
            cfg.iters,
            || {
                let s = &states[idx & 15];
                idx = idx.wrapping_add(1);
                arena.clear();
                let id = arena.push_state(black_box(s));
                arena.restore_into(id, &mut restored);
                black_box(restored.piles[0].len() as u64)
            },
        );

        let mut hasher_s = BenchHasher::new(&game);
        let mut idx3 = 0usize;
        run_bench(
            cfg,
            records,
            &format!("hash_state/{label}"),
            cfg.iters,
            || {
                let s = &states[idx3 & 15];
                idx3 = idx3.wrapping_add(1);
                hasher_s.forget_all();
                let h = hasher_s.hash_state(black_box(s));
                black_box(h as u64)
            },
        );
    }
}

fn bench_compiled_cond(cfg: &Config, records: &mut Vec<BenchRecord>) {
    let game = Game::new(presets::klondike1()).unwrap();
    let states = sample_states(&game, 16);
    let tab_gi = game
        .rules()
        .groups
        .iter()
        .position(|g| g.name == "tableau")
        .unwrap();
    let tab_start = 2 + 4; // stock(1) + waste(1) + foundation(4)

    let leaf = CompiledCond::compile(&game, tab_gi, &Cond::Empty(Target::Stock)).unwrap();
    let all_in =
        CompiledCond::compile(&game, tab_gi, &Cond::Empty(Target::AllIn("tableau".into())))
            .unwrap();
    let compound = CompiledCond::compile(
        &game,
        tab_gi,
        &Cond::All(vec![
            Cond::Any(vec![
                Cond::Empty(Target::Stock),
                Cond::NonEmpty(Target::Waste),
            ]),
            Cond::Not(Box::new(Cond::Full(Target::SameIndex("foundation".into())))),
            Cond::CardCount {
                target: Target::Group("tableau".into()),
                cmp: Cmp::Ge,
                n: 10,
            },
            Cond::Round { cmp: Cmp::Lt, n: 3 },
            Cond::PileIndex { cmp: Cmp::Ge, n: 0 },
            Cond::From(Target::AnyIn("tableau".into())),
        ]),
    )
    .unwrap();

    let mut idx = 0usize;
    run_bench(
        cfg,
        records,
        "compiled_cond/leaf_empty_stock",
        cfg.iters * 4,
        || {
            let s = &states[idx & 15];
            let p = tab_start + (idx % 7) as u16;
            idx = idx.wrapping_add(1);
            u64::from(leaf.eval(&game, black_box(s), p, None))
        },
    );

    let mut idx2 = 0usize;
    run_bench(
        cfg,
        records,
        "compiled_cond/quantified_all_in",
        cfg.iters * 4,
        || {
            let s = &states[idx2 & 15];
            let p = tab_start + (idx2 % 7) as u16;
            idx2 = idx2.wrapping_add(1);
            u64::from(all_in.eval(&game, black_box(s), p, None))
        },
    );

    let mut idx3 = 0usize;
    run_bench(
        cfg,
        records,
        "compiled_cond/compound_tree",
        cfg.iters * 4,
        || {
            let s = &states[idx3 & 15];
            let p = tab_start + (idx3 % 7) as u16;
            let from = tab_start + ((idx3 + 1) % 7) as u16;
            idx3 = idx3.wrapping_add(1);
            u64::from(compound.eval(&game, black_box(s), p, Some(from)))
        },
    );
}

fn main() {
    let cfg = parse_args();
    let mut records = Vec::new();
    if !cfg.json {
        println!(
            "Dealbreaker micro-benchmarks (iters={}, samples={})",
            cfg.iters, cfg.samples
        );
        println!("{}", "-".repeat(98));
    }
    bench_gen_actions(&cfg, &mut records);
    if !cfg.json {
        println!("{}", "-".repeat(98));
    }
    bench_play_undo(&cfg, &mut records);
    if !cfg.json {
        println!("{}", "-".repeat(98));
    }
    bench_board_and_hash(&cfg, &mut records);
    if !cfg.json {
        println!("{}", "-".repeat(98));
    }
    bench_compiled_cond(&cfg, &mut records);
    if cfg.json {
        println!("{}", serde_json::to_string_pretty(&records).unwrap());
    } else {
        println!("{}", "-".repeat(98));
    }
}
