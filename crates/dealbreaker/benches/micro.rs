//! Zero-dependency micro-benchmarks for Dealbreaker hot paths.
//!
//! Run with:
//! ```sh
//! cargo bench -p dealbreaker --bench micro
//! cargo bench -p dealbreaker --bench micro -- --iters 200000 --filter hash
//! ```

use std::hint::black_box;
use std::time::Instant;

use dealbreaker::game::{Board, CompiledCond, UndoJournal};
use dealbreaker::solver::BenchHasher;
use dealbreaker::{presets, Cmp, Cond, Game, Move, Rules, State, Target};

struct Config {
    iters: usize,
    filter: Option<String>,
}

fn parse_args() -> Config {
    let mut cfg = Config {
        iters: 200_000,
        filter: None,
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
            "--filter" => {
                cfg.filter = Some(args.next().expect("--filter requires a value"));
            }
            "--help" | "-h" => {
                eprintln!("Usage: micro [--iters N] [--filter SUBSTR]");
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

fn run_bench<F: FnMut() -> u64>(cfg: &Config, name: &str, iters: usize, mut f: F) {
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

    let t0 = Instant::now();
    let mut acc = 0u64;
    for _ in 0..iters {
        acc = acc.wrapping_add(f());
    }
    let elapsed = t0.elapsed();
    black_box(acc);

    let ns_total = elapsed.as_secs_f64() * 1e9;
    let ns_per_op = ns_total / iters as f64;
    let ops_per_sec = iters as f64 / elapsed.as_secs_f64();
    println!(
        "{:<44} {:>8} iters | {:>8.2} ns/op | {:>8.2} M ops/s",
        name,
        iters,
        ns_per_op,
        ops_per_sec / 1e6,
    );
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

fn bench_gen_actions(cfg: &Config) {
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
        run_bench(cfg, &format!("gen_actions/{label}"), cfg.iters, || {
            let s = &states[idx & 15];
            idx = idx.wrapping_add(1);
            buf.clear();
            game.gen_actions_into(black_box(s), None, &mut buf);
            black_box(buf.len() as u64)
        });
    }
}

fn bench_play_undo(cfg: &Config) {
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
        run_bench(cfg, &format!("apply_undo/{label}"), cfg.iters, || {
            let (s, mv) = &mut pairs[idx % n];
            idx = idx.wrapping_add(1);
            let mark = game.apply_recorded(s, *mv, &mut journal);
            game.undo_recorded(s, &mut journal, mark);
            black_box(s.piles[0].len() as u64)
        });

        let mut idx2 = 0usize;
        run_bench(cfg, &format!("play_undo/{label}"), cfg.iters, || {
            let (s, mv) = &mut pairs[idx2 % n];
            idx2 = idx2.wrapping_add(1);
            let mark = game.play_recorded(s, *mv, &mut journal).unwrap();
            game.undo_recorded(s, &mut journal, mark);
            black_box(s.piles[0].len() as u64)
        });
    }
}

fn bench_board_and_hash(cfg: &Config) {
    let suite: [(&str, Rules); 4] = [
        ("klondike", presets::klondike1()),
        ("freecell", presets::freecell()),
        ("spider4", presets::spider(4)),
        ("pyramid", presets::pyramid()),
    ];
    for (label, rules) in suite {
        let game = Game::new(rules).unwrap();
        let states = sample_states(&game, 16);
        let boards: Vec<Board> = states.iter().map(Board::from_state).collect();

        let mut idx = 0usize;
        run_bench(cfg, &format!("board_from_state/{label}"), cfg.iters, || {
            let s = &states[idx & 15];
            idx = idx.wrapping_add(1);
            let b = Board::from_state(black_box(s));
            black_box(b.num_piles() as u64)
        });

        let mut reusable = Board::from_state(&states[0]);
        let mut idx2 = 0usize;
        run_bench(
            cfg,
            &format!("board_sync_from_state/{label}"),
            cfg.iters,
            || {
                let s = &states[idx2 & 15];
                idx2 = idx2.wrapping_add(1);
                reusable.sync_from_state(black_box(s));
                black_box(reusable.pile_len(0) as u64)
            },
        );

        let mut hasher_s = BenchHasher::new(&game);
        let mut idx3 = 0usize;
        run_bench(cfg, &format!("hash_state/{label}"), cfg.iters, || {
            let s = &states[idx3 & 15];
            idx3 = idx3.wrapping_add(1);
            hasher_s.forget_all();
            let h = hasher_s.hash_state(black_box(s));
            black_box(h as u64)
        });

        let mut hasher_b = BenchHasher::new(&game);
        let mut idx4 = 0usize;
        run_bench(cfg, &format!("hash_board/{label}"), cfg.iters, || {
            let b = &boards[idx4 & 15];
            idx4 = idx4.wrapping_add(1);
            hasher_b.forget_all();
            let h = hasher_b.hash_board(black_box(b));
            black_box(h as u64)
        });
    }
}

fn bench_compiled_cond(cfg: &Config) {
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
    run_bench(cfg, "compiled_cond/leaf_empty_stock", cfg.iters * 4, || {
        let s = &states[idx & 15];
        let p = tab_start + (idx % 7) as u16;
        idx = idx.wrapping_add(1);
        u64::from(leaf.eval(&game, black_box(s), p, None))
    });

    let mut idx2 = 0usize;
    run_bench(
        cfg,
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
    run_bench(cfg, "compiled_cond/compound_tree", cfg.iters * 4, || {
        let s = &states[idx3 & 15];
        let p = tab_start + (idx3 % 7) as u16;
        let from = tab_start + ((idx3 + 1) % 7) as u16;
        idx3 = idx3.wrapping_add(1);
        u64::from(compound.eval(&game, black_box(s), p, Some(from)))
    });
}

fn main() {
    let cfg = parse_args();
    println!("Dealbreaker micro-benchmarks (iters={})", cfg.iters);
    println!("{}", "-".repeat(86));
    bench_gen_actions(&cfg);
    println!("{}", "-".repeat(86));
    bench_play_undo(&cfg);
    println!("{}", "-".repeat(86));
    bench_board_and_hash(&cfg);
    println!("{}", "-".repeat(86));
    bench_compiled_cond(&cfg);
    println!("{}", "-".repeat(86));
}
