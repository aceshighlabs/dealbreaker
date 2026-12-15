//! The solver's pruning (symmetry, safe autoplay, talon compression, sink hashing, the fast
//! phase) must never change a verdict. Small games are searched exhaustively both ways.

mod common;

use common::{assert_wins, brute_force, brute_force_max, parallel_map};
use dealbreaker::*;

fn small(ranks: std::ops::RangeInclusive<u8>, suits: &[Suit], copies: u8) -> Pack {
    Pack::new(suits, &ranks.collect::<Vec<_>>()).with_copies(copies)
}

fn mini_klondike(draw: u16, redeals: Option<u32>) -> Rules {
    let mut r = presets::klondike1();
    r.name = format!("mini klondike draw {draw}");
    r.pack = small(1..=4, &Suit::ALL, 1);
    r.groups[3].count = 3;
    r.groups[3].empty = Some(EmptyRule::Rank(4));
    r.deal = vec![
        DealStep::to("tableau").counts(&[0, 1, 2]).down(),
        DealStep::to("tableau").each(1),
        DealStep::to("stock").rest().down(),
    ];
    let st = r.stock.as_mut().unwrap();
    st.count = draw;
    st.unlimited_redeals = redeals.is_none();
    st.redeals = redeals.unwrap_or(0);
    r
}

fn mini_freecell(by: BuildBy) -> Rules {
    let mut r = presets::freecell();
    r.name = "mini freecell".into();
    r.pack = small(1..=6, &Suit::ALL, 1);
    r.groups[0].count = 1;
    r.groups[2].count = 4;
    r.groups[2].build = Some(Build::new(by, Dir::Down));
    r
}

fn mini_spider() -> Rules {
    let mut r = presets::spider(2);
    r.name = "mini spider".into();
    r.pack = small(1..=5, &[Suit::Spades, Suit::Hearts], 2);
    r.groups[1].count = 4;
    r.groups[2].count = 4;
    r.deal = vec![
        DealStep::to("tableau").each(2).down(),
        DealStep::to("tableau").each(1),
        DealStep::to("stock").rest().down(),
    ];
    r
}

fn mini_yukon() -> Rules {
    let mut r = presets::yukon();
    r.name = "mini yukon".into();
    r.pack = small(1..=6, &Suit::ALL, 1);
    r.groups[1].count = 4;
    r.groups[1].empty = Some(EmptyRule::Rank(6));
    r.deal = vec![
        DealStep::to("tableau").counts(&[0, 1, 2, 3]).down(),
        DealStep::to("tableau").counts(&[3, 5, 5, 5]),
    ];
    r
}

fn mini_golf() -> Rules {
    let mut r = presets::golf();
    r.name = "mini golf".into();
    r.pack = small(1..=13, &[Suit::Spades, Suit::Hearts], 1);
    r.groups[2].count = 4;
    r.deal = vec![
        DealStep::to("tableau").each(4),
        DealStep::to("foundation").each(1),
        DealStep::to("stock").rest().down(),
    ];
    r
}

fn mini_pyramid() -> Rules {
    let mut r = presets::pyramid();
    r.name = "mini pyramid".into();
    r.pack = small(1..=13, &[Suit::Spades, Suit::Hearts], 1);
    r.groups[3].count = 10;
    r.groups[3].layout = Some(Layout::Pyramid { rows: 4 });
    r.stock.as_mut().unwrap().redeals = 1;
    r
}

fn mini_canfield() -> Rules {
    let mut r = presets::canfield();
    r.name = "mini canfield".into();
    r.pack = small(1..=5, &Suit::ALL, 1);
    r.deal = vec![
        DealStep::to("reserve").each(3).down(),
        DealStep::to("reserve").each(1),
        DealStep::to("foundation").piles(&[0]).each(1).set_base(),
        DealStep::to("tableau").each(1),
        DealStep::to("stock").rest().down(),
    ];
    r.stock.as_mut().unwrap().count = 2;
    r
}

/// Empty tableau piles take only the card one rank below the foundations' base (Penguin), going
/// round the stripped pack: with an ace as the base that is the five.
fn mini_base_offset() -> Rules {
    let mut r = mini_canfield();
    r.name = "mini base offset".into();
    let t = r.groups.iter_mut().find(|g| g.name == "tableau").unwrap();
    t.refill_from.clear();
    t.empty = Some(EmptyRule::DealtBaseOffset(-1));
    r
}

fn mini_aces_up() -> Rules {
    let mut r = presets::aces_up();
    r.name = "mini aces up".into();
    r.pack = Pack::new(&Suit::ALL, &[10, 11, 12, 13, 1]);
    r.win = WinRule::Count {
        group: "discard".into(),
        cards: 16,
    };
    r
}

fn mini_scorpion() -> Rules {
    let mut r = presets::scorpion();
    r.name = "mini scorpion".into();
    r.pack = small(1..=6, &Suit::ALL, 1);
    r.groups[2].count = 4;
    r.groups[2].empty = Some(EmptyRule::Rank(6));
    r.deal = vec![
        DealStep::to("tableau").piles(&[0, 1]).each(2).down(),
        DealStep::to("tableau").counts(&[3, 3, 5, 5]),
        DealStep::to("stock").rest().down(),
    ];
    r
}

fn mini_calculation() -> Rules {
    let mut r = presets::calculation();
    r.name = "mini calculation".into();
    r.pack = small(1..=5, &Suit::ALL, 1);
    r.groups[2].max_cards = Some(5);
    r.groups[3].count = 1;
    r
}

fn mini_sir_tommy() -> Rules {
    let mut r = presets::sir_tommy();
    r.name = "mini sir tommy".into();
    r.pack = small(1..=4, &Suit::ALL, 1);
    r.groups[3].count = 1;
    r
}

fn mini_bisley() -> Rules {
    let mut r = presets::bisley();
    r.name = "mini bisley".into();
    r.pack = small(1..=6, &Suit::ALL, 1);
    r.groups[0].piles[0].empty = Some(EmptyRule::Rank(6));
    r.groups[1].count = 5;
    r.deal = vec![
        DealStep::to("foundation").piles(&[0, 1, 2, 3]).ranks(&[1]),
        DealStep::to("tableau").counts(&[4, 4, 4, 4, 4]),
    ];
    r
}

fn mini_elevens() -> Rules {
    let mut r = presets::elevens();
    r.name = "mini elevens".into();
    r.pack = small(1..=13, &[Suit::Spades, Suit::Hearts], 1);
    r.groups[2].count = 5;
    r.win = WinRule::Count {
        group: "discard".into(),
        cards: 26,
    };
    r
}

fn mini_nestor() -> Rules {
    let mut r = presets::nestor();
    r.name = "mini nestor".into();
    r.pack = small(1..=7, &[Suit::Spades, Suit::Hearts], 1);
    r.groups[2].count = 5;
    r.deal = vec![
        DealStep::to("tableau").each(2),
        DealStep::to("reserve").each(1),
    ];
    r.win = WinRule::Count {
        group: "discard".into(),
        cards: 14,
    };
    r
}

/// Refills from the waste then the stock, and a stock that deals by itself.
fn mini_autofill() -> Rules {
    let mut r = mini_klondike(1, Some(1));
    r.name = "mini autofill".into();
    r.groups[3].empty = Some(EmptyRule::None);
    r.groups[3].refill_from = vec!["waste".into(), "stock".into()];
    r.stock.as_mut().unwrap().auto = true;
    r
}

fn mini_cruel() -> Rules {
    let mut r = presets::cruel();
    r.name = "mini cruel".into();
    r.pack = small(1..=5, &Suit::ALL, 1);
    r.groups[1].count = 4;
    r
}

/// Cruel whose foundations give cards back, so the tableau can hold more than four cards a pile
/// when it is gathered and dealt again.
fn mini_cruel_giving_back() -> Rules {
    let mut r = mini_cruel();
    r.name = "mini cruel, cards come back".into();
    r.groups[0] = r.groups[0].clone().moves(MoveUnit::Top);
    r
}

fn mini_lucie() -> Rules {
    let mut r = presets::la_belle_lucie();
    r.name = "mini la belle lucie".into();
    r.pack = small(1..=5, &Suit::ALL, 1);
    r.groups[1].count = 7;
    r.deal = vec![
        DealStep::to("tableau").piles(&[0, 1, 2, 3, 4, 5]).each(3),
        DealStep::to("tableau").piles(&[6]).each(2),
    ];
    r.redeal.as_mut().unwrap().times = 1;
    r
}

fn mini_montana() -> Rules {
    let mut r = presets::montana();
    r.name = "mini montana".into();
    r.pack = small(1..=6, &[Suit::Spades, Suit::Hearts], 1);
    r.groups[1].count = 12;
    r.groups[1].layout = Some(Layout::Grid { columns: 6 });
    r.win = WinRule::Rows {
        group: "tableau".into(),
        length: Some(5),
    };
    r.redeal.as_mut().unwrap().times = 1;
    r
}

fn mini_gaps() -> Rules {
    let mut r = mini_montana();
    r.name = "mini gaps".into();
    r.redeal = None;
    r
}

fn mini_monte_carlo() -> Rules {
    let mut r = presets::monte_carlo();
    r.name = "mini monte carlo".into();
    r.pack = small(1..=8, &[Suit::Spades, Suit::Hearts], 1);
    r.groups[2].count = 9;
    r.groups[2].layout = Some(Layout::Grid { columns: 3 });
    r.win = WinRule::Count {
        group: "discard".into(),
        cards: 16,
    };
    r
}

fn mini_accordion() -> Rules {
    let mut r = presets::accordion();
    r.name = "mini accordion".into();
    r.pack = small(1..=4, &Suit::ALL, 1);
    r.groups[1].count = 16;
    r
}

fn check(rules: Rules, seeds: std::ops::Range<u64>) {
    let g = Game::new(rules).unwrap();
    let seeds: Vec<u64> = seeds.collect();
    let outcomes = parallel_map(&seeds, |&seed| {
        let s = g.deal(seed);
        let truth = brute_force(&g, &s, 2_000_000).expect("mini game too big to brute-force");
        for strategy in [Strategy::Auto, Strategy::DepthFirst, Strategy::BestFirst] {
            let opts = SolveOptions::default()
                .strategy(strategy)
                .max_states(10_000_000);
            let r = solve(&g, &s, &opts);
            match (&r.outcome, truth) {
                (Outcome::Solved(m), true) => assert_wins(&g, &s, m),
                (Outcome::Unsolvable, false) => {}
                (o, t) => panic!(
                    "{} seed {seed} {strategy:?}: solver says {o:?}, brute force says {t}",
                    g.name()
                ),
            }
        }
        truth
    });
    let won = outcomes.iter().filter(|&&t| t).count();
    let lost = outcomes.len() - won;
    println!("{}: {won} won, {lost} lost", g.name());
    assert!(
        won > 0,
        "{}: no winnable deals in the sample, test is weak",
        g.name()
    );
}

#[test]
fn klondike_draw1_unlimited() {
    check(mini_klondike(1, None), 0..40);
}

#[test]
fn klondike_draw3_limited() {
    check(mini_klondike(3, Some(1)), 0..40);
}

#[test]
fn klondike_draw2_single_pass() {
    check(mini_klondike(2, Some(0)), 0..40);
}

#[test]
fn freecell_alternate() {
    check(mini_freecell(BuildBy::Alternate), 0..40);
}

#[test]
fn freecell_suit() {
    check(mini_freecell(BuildBy::Suit), 0..40);
}

#[test]
fn spider() {
    check(mini_spider(), 0..40);
}

#[test]
fn yukon() {
    check(mini_yukon(), 0..40);
}

#[test]
fn golf() {
    check(mini_golf(), 0..40);
}

#[test]
fn pyramid() {
    check(mini_pyramid(), 0..40);
}

#[test]
fn canfield() {
    check(mini_canfield(), 0..40);
}

#[test]
fn base_offset() {
    check(mini_base_offset(), 0..40);
}

#[test]
fn base_offset_in_json() {
    let r = mini_base_offset();
    let json = r.to_json();
    assert!(json.contains("\"dealt_base_offset\": -1"), "{json}");
    let back = Rules::from_json(&json).unwrap();
    assert_eq!(back.to_json(), json);
}

/// The rule itself, on a hand-built position: with an ace as the dealt base, an empty tableau
/// pile takes the five (the rank below an ace in a five-rank pack) and nothing else.
#[test]
fn base_offset_picks_the_card_below_the_base() {
    let game = Game::new(mini_base_offset()).unwrap();
    let all: Vec<String> = ["S", "H", "D", "C"]
        .iter()
        .flat_map(|s| (1..=5).map(move |r| format!("{r}{s}")))
        .collect();
    let on_table = ["5S", "4S", "3H"];
    let stock: Vec<String> = all
        .iter()
        .filter(|c| !on_table.contains(&c.as_str()))
        .map(|c| format!("~{c}"))
        .collect();
    let json = serde_json::json!({
        "piles": {
            "tableau": [[], ["5S"], ["4S"], ["3H"]],
            "stock": [stock],
        },
        "base_rank": 1,
    });
    let state = game.state_from_json(&json.to_string()).unwrap();
    let onto_empty: Vec<String> = game
        .legal_steps(&state)
        .iter()
        .filter_map(|st| match st {
            Step::Move { from, to, .. } if to.group == "tableau" && to.index == 0 => {
                Some(from.to_string())
            }
            _ => None,
        })
        .collect();
    assert_eq!(onto_empty, vec!["tableau 2".to_string()], "only the five");
}

#[test]
fn cruel_giving_back() {
    check(mini_cruel_giving_back(), 0..40);
}

/// A redeal only rearranges cards: after every step of random play, every card of the pack is
/// still on the table, including when more cards are gathered than `per_pile` for every pile.
#[test]
fn regroup_keeps_every_card() {
    let game = Game::new(mini_cruel_giving_back()).unwrap();
    let pack = 20;
    let mut surplus_redeals = 0;
    for seed in 0..30u64 {
        let mut state = game.deal(seed);
        let mut rng = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        for _ in 0..120 {
            let steps = game.legal_steps(&state);
            if steps.is_empty() {
                break;
            }
            rng = rng
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let step = &steps[(rng >> 33) as usize % steps.len()];
            if *step == Step::Redeal {
                let json: serde_json::Value =
                    serde_json::from_str(&game.state_to_json(&state)).unwrap();
                let on_tableau: usize = json["piles"]["tableau"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| p.as_array().unwrap().len())
                    .sum();
                if on_tableau > 4 * 4 {
                    surplus_redeals += 1;
                }
            }
            game.play_step(&mut state, step).unwrap();
            let json: serde_json::Value =
                serde_json::from_str(&game.state_to_json(&state)).unwrap();
            let total: usize = json["piles"]
                .as_object()
                .unwrap()
                .values()
                .map(|group| {
                    group
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|p| p.as_array().unwrap().len())
                        .sum::<usize>()
                })
                .sum();
            assert_eq!(total, pack, "seed {seed}: {step} lost or added a card");
        }
    }
    assert!(
        surplus_redeals > 0,
        "the walks never gathered a surplus; the test proves nothing"
    );
}

#[test]
fn aces_up() {
    check(mini_aces_up(), 0..40);
}

#[test]
fn scorpion() {
    check(mini_scorpion(), 0..40);
}

#[test]
fn calculation() {
    check(mini_calculation(), 0..40);
}

#[test]
fn sir_tommy() {
    check(mini_sir_tommy(), 0..40);
}

#[test]
fn bisley() {
    check(mini_bisley(), 0..40);
}

#[test]
fn elevens() {
    check(mini_elevens(), 0..40);
}

#[test]
fn nestor() {
    check(mini_nestor(), 0..40);
}

#[test]
fn autofill() {
    check(mini_autofill(), 0..40);
}

#[test]
fn cruel() {
    check(mini_cruel(), 0..40);
}

#[test]
fn la_belle_lucie() {
    check(mini_lucie(), 0..40);
}

#[test]
fn montana() {
    check(mini_montana(), 0..40);
}

#[test]
fn gaps() {
    check(mini_gaps(), 0..40);
}

#[test]
fn monte_carlo() {
    check(mini_monte_carlo(), 0..40);
}

#[test]
fn accordion() {
    check(mini_accordion(), 0..40);
}

/// Every ordering of a tiny pack, so losing Accordion deals are covered too.
#[test]
fn accordion_all_orders() {
    let mut r = presets::accordion();
    r.pack = small(1..=2, &[Suit::Spades, Suit::Hearts, Suit::Clubs], 1);
    r.groups[1].count = 6;
    let g = Game::new(r).unwrap();
    let cards = g.pack_cards();
    let mut lost = 0;
    let mut order: Vec<usize> = (0..cards.len()).collect();
    // Heap's algorithm over all 720 orders.
    let mut c = vec![0; order.len()];
    let mut i = 0;
    let mut check_one = |order: &[usize]| {
        let deck: Vec<Card> = order.iter().map(|&k| cards[k]).collect();
        let s = g.deal_ordered(&deck).unwrap();
        let truth = brute_force(&g, &s, 1_000_000).unwrap();
        let r = solve(&g, &s, &SolveOptions::default());
        match (&r.outcome, truth) {
            (Outcome::Solved(m), true) => assert_wins(&g, &s, m),
            (Outcome::Unsolvable, false) => lost += 1,
            (o, t) => panic!("{deck:?}: solver {o:?}, brute force {t}"),
        }
    };
    check_one(&order);
    while i < order.len() {
        if c[i] < i {
            if i % 2 == 0 {
                order.swap(0, i)
            } else {
                order.swap(c[i], i)
            }
            check_one(&order);
            c[i] += 1;
            i = 0;
        } else {
            c[i] = 0;
            i += 1;
        }
    }
    assert!(lost > 0, "expected some losing orders");
}

/// A hooked game: an empty tableau pile takes only a king or queen, and aces go to the
/// foundations by themselves. Pruning is off for hooked games, so verdicts must still match.
#[derive(Debug)]
struct OddRules;

impl Hooks for OddRules {
    fn accepts(&self, g: &Game, s: &State, from: u16, to: u16, n: usize) -> Option<bool> {
        let to_ref = g.pile_ref(to);
        if to_ref.group == "tableau" && s.piles[to as usize].is_empty() {
            let pile = &s.piles[from as usize];
            let card = pile[pile.len() - n];
            if card.rank() < 5 {
                return Some(false);
            }
        }
        None
    }

    fn auto_moves(&self, g: &Game, s: &State) -> Vec<(u16, u16, u16)> {
        let found = g.pile_index("foundation", 0).unwrap();
        let first_empty = (found..found + 4).find(|&p| s.piles[p as usize].is_empty());
        for p in 0..s.piles.len() as u16 {
            if g.pile_ref(p).group == "tableau"
                && s.piles[p as usize].last().is_some_and(|c| c.rank() == 1)
            {
                if let Some(f) = first_empty {
                    return vec![(p, f, 1)];
                }
            }
        }
        Vec::new()
    }
}

#[test]
fn hooks() {
    let g = Game::with_hooks(
        mini_freecell(BuildBy::Alternate),
        std::sync::Arc::new(OddRules),
    )
    .unwrap();
    let (mut won, mut lost) = (0, 0);
    for seed in 0..40 {
        let s = g.deal(seed);
        let truth = brute_force(&g, &s, 2_000_000).unwrap();
        for strategy in [Strategy::Auto, Strategy::DepthFirst, Strategy::BestFirst] {
            let r = solve(
                &g,
                &s,
                &SolveOptions::default()
                    .strategy(strategy)
                    .max_states(10_000_000),
            );
            match (&r.outcome, truth) {
                (Outcome::Solved(m), true) => assert_wins(&g, &s, m),
                (Outcome::Unsolvable, false) => {}
                (o, t) => panic!("hooks seed {seed} {strategy:?}: solver {o:?}, brute force {t}"),
            }
        }
        if truth {
            won += 1
        } else {
            lost += 1
        }
    }
    println!("hooked mini freecell: {won} won, {lost} lost");
    assert!(won > 0 && lost > 0);
}

/// Poker Squares in miniature: a five-by-two grid, six cards placed (six more are set aside
/// face down at the deal). With `any_pool`, the set-aside pile could take cards from anywhere,
/// so the solver can't assume the next cards are exactly the stock's.
fn mini_poker(table: PokerTable, any_pool: bool, target: u32) -> Rules {
    let mut r = presets::poker_squares();
    r.name = format!("mini poker squares (any pool: {any_pool})");
    r.pack = small(1..=6, &[Suit::Spades, Suit::Hearts], 1);
    r.groups[2].count = 10;
    let mut aside = GroupRules::new("aside", PileKind::Foundation, 1)
        .build(BuildBy::None, Dir::Down)
        .empty(EmptyRule::None);
    if !any_pool {
        aside = aside.accepts_from(&["stock"]);
    }
    r.groups.push(aside);
    r.deal = vec![
        DealStep::to("aside").each(6).down(),
        DealStep::to("stock").rest().down(),
    ];
    r.score.as_mut().unwrap().hands = Hands::Poker(table);
    r.win = WinRule::Score { at_least: target };
    r
}

/// Points that don't follow the hands' ranking, so the bound can't lean on that order.
fn odd_points() -> PokerTable {
    let mut p = PokerPoints::default();
    p.pair = 3;
    p.two_pair = 2;
    p.three = 4;
    p.straight = 8;
    p.flush = 1;
    p.full_house = 5;
    p.four = 6;
    p.straight_flush = 9;
    p.royal_flush = 10;
    PokerTable::Points(p)
}

fn check_max(rules: Rules, seeds: std::ops::Range<u64>) {
    let g = Game::new(rules).unwrap();
    let seeds: Vec<u64> = seeds.collect();
    let mut scores = parallel_map(&seeds, |&seed| {
        let s = g.deal(seed);
        let truth = brute_force_max(&g, &s, 2_000_000).expect("mini game too big to brute-force");
        for strategy in [Strategy::Auto, Strategy::DepthFirst, Strategy::BestFirst] {
            let opts = SolveOptions::default()
                .strategy(strategy)
                .max_states(10_000_000);
            let r = maximize(&g, &s, &opts);
            assert!(
                r.proven,
                "{} seed {seed} {strategy:?}: not proven",
                g.name()
            );
            assert_eq!(r.score, truth, "{} seed {seed} {strategy:?}", g.name());
            let mut end = s.clone();
            for &m in &r.moves {
                g.play(&mut end, m).unwrap();
            }
            assert!(
                g.legal_moves(&end).is_empty(),
                "{} seed {seed}: line doesn't finish",
                g.name()
            );
            assert_eq!(
                g.score(&end),
                Some(truth),
                "{} seed {seed}: line scores wrong",
                g.name()
            );
        }
        truth
    });
    println!("{}: best scores {scores:?}", g.name());
    scores.sort();
    scores.dedup();
    assert!(
        scores.len() > 2,
        "{}: too little variety, test is weak",
        g.name()
    );
}

#[test]
fn poker_squares_best_american() {
    check_max(
        mini_poker(PokerTable::Named(PokerScoring::American), false, 1),
        0..12,
    );
}

#[test]
fn poker_squares_best_american_any_pool() {
    check_max(
        mini_poker(PokerTable::Named(PokerScoring::American), true, 1),
        12..24,
    );
}

#[test]
fn poker_squares_best_odd_points() {
    check_max(mini_poker(odd_points(), false, 1), 24..36);
}

#[test]
fn poker_squares_target_american() {
    check(
        mini_poker(PokerTable::Named(PokerScoring::American), false, 15),
        0..16,
    );
}

#[test]
fn poker_squares_target_odd_points() {
    check(mini_poker(odd_points(), true, 9), 16..32);
}

// ----- Jokers ----------------------------------------------------------------------------

/// The same game with `n` jokers added, wild on the named groups as well as the default ones.
fn with_jokers(mut r: Rules, n: u8, also_wild: &[&str]) -> Rules {
    r.name = format!("{} + {n} joker(s)", r.name);
    r.pack.jokers = n;
    for g in &mut r.groups {
        if also_wild.contains(&g.name.as_str()) {
            g.wild = Some(true);
        }
    }
    r
}

#[test]
fn jokers_klondike() {
    check(with_jokers(mini_klondike(1, None), 1, &[]), 0..40);
    check(with_jokers(mini_klondike(3, Some(0)), 2, &[]), 40..80);
}

/// A joker on a foundation stands for the next card, and blocks the card it stood for.
#[test]
fn jokers_wild_foundations() {
    check(
        with_jokers(mini_klondike(1, Some(1)), 1, &["foundation"]),
        0..40,
    );
}

#[test]
fn jokers_freecell() {
    check(
        with_jokers(mini_freecell(BuildBy::Alternate), 1, &[]),
        0..40,
    );
    check(with_jokers(mini_freecell(BuildBy::Suit), 2, &[]), 40..80);
}

#[test]
fn jokers_spider() {
    check(with_jokers(mini_spider(), 1, &[]), 0..40);
}

#[test]
fn jokers_yukon() {
    let mut r = with_jokers(mini_yukon(), 1, &[]);
    r.deal[1] = DealStep::to("tableau").counts(&[4, 5, 5, 5]);
    let mut by_suit = r.clone();
    by_suit.name += ", by suit";
    by_suit.groups[1].build = Some(Build::new(BuildBy::Suit, Dir::Down));
    check(by_suit, 0..40);
    // Not wild: the joker is dead weight that only an empty pile taking anything would hold.
    r.name += ", not wild";
    r.groups[1].wild = Some(false);
    r.groups[1].empty = Some(EmptyRule::Any);
    check(r, 40..80);
}

#[test]
fn jokers_golf() {
    check(with_jokers(mini_golf(), 1, &["foundation"]), 0..40);
}

#[test]
fn jokers_removal() {
    check(with_jokers(mini_pyramid(), 1, &[]), 0..40);
    // Two jokers in place of the sevens, so the deal still fits.
    let mut nestor = with_jokers(mini_nestor(), 2, &[]);
    nestor.pack.ranks = (1..=6).collect();
    check(nestor, 0..40);
    check(with_jokers(mini_elevens(), 1, &[]), 0..40);
}

/// A joker can fill a gap as the card after its left neighbour, and stands in a built row.
#[test]
fn jokers_gaps() {
    let mut r = with_jokers(mini_gaps(), 1, &[]);
    r.groups[1].count = 14;
    r.groups[1].layout = Some(Layout::Grid { columns: 7 });
    check(r, 0..40);
}

/// Jokers in Poker Squares: wild in every hand, with points that do and don't follow the
/// hands' ranking (English pays less for a flush than a straight).
fn joker_poker_rules(table: PokerTable, any_pool: bool, n: u8, target: u32) -> Rules {
    let mut r = with_jokers(mini_poker(table, any_pool, target), n, &[]);
    r.deal[0] = DealStep::to("aside").each(6 + n as u16).down();
    r
}

#[test]
fn jokers_poker_squares_american() {
    check_max(
        joker_poker_rules(PokerTable::Named(PokerScoring::American), false, 1, 1),
        0..12,
    );
}

#[test]
fn jokers_poker_squares_english_two_jokers() {
    check_max(
        joker_poker_rules(PokerTable::Named(PokerScoring::English), false, 2, 1),
        12..24,
    );
}

#[test]
fn jokers_poker_squares_odd_points() {
    check_max(joker_poker_rules(odd_points(), true, 1, 1), 24..36);
}

#[test]
fn jokers_poker_squares_target() {
    check(
        joker_poker_rules(PokerTable::Named(PokerScoring::American), false, 1, 20),
        0..16,
    );
}

/// Cribbage Squares in miniature: a four-by-two grid (two four-card rows, four two-card
/// columns) from a twelve-card pack, the starter turned after the grid is full.
fn mini_cribbage(starter: &str, any_pool: bool, target: u32) -> Rules {
    let mut r = presets::cribbage_squares();
    r.name = format!("mini cribbage squares (starter: {starter}, any pool: {any_pool})");
    r.pack = Pack::new(&[Suit::Spades, Suit::Hearts], &[3, 4, 5, 6, 10, 11]);
    r.groups[2].count = 8;
    r.groups[2].layout = Some(Layout::Grid { columns: 4 });
    let mut aside = GroupRules::new("aside", PileKind::Foundation, 1)
        .build(BuildBy::None, Dir::Down)
        .empty(EmptyRule::None);
    if !any_pool {
        aside = aside.accepts_from(&["stock"]);
    }
    r.groups.push(aside);
    r.deal = vec![DealStep::to("aside").each(2).down()];
    if starter == "fixed" {
        r.groups.push(
            GroupRules::new("starter", PileKind::Reserve, 1)
                .moves(MoveUnit::None)
                .empty(EmptyRule::None),
        );
        r.deal.push(DealStep::to("starter").each(1));
        if let Hands::Cribbage(c) = &mut r.score.as_mut().unwrap().hands {
            c.starter = Some("starter".into());
        }
    }
    r.deal.push(DealStep::to("stock").rest().down());
    r.win = WinRule::Score { at_least: target };
    r
}

#[test]
fn cribbage_squares_best_waste() {
    check_max(mini_cribbage("waste", false, 1), 0..12);
}

#[test]
fn cribbage_squares_best_waste_any_pool() {
    check_max(mini_cribbage("waste", true, 1), 12..24);
}

#[test]
fn cribbage_squares_best_fixed() {
    check_max(mini_cribbage("fixed", false, 1), 24..36);
}

#[test]
fn cribbage_squares_best_joker() {
    check_max(
        with_jokers(mini_cribbage("waste", false, 1), 1, &[]),
        36..48,
    );
}

#[test]
fn cribbage_squares_best_odd_points() {
    let mut odd = mini_cribbage("fixed", true, 1);
    if let Hands::Cribbage(c) = &mut odd.score.as_mut().unwrap().hands {
        let p = &mut c.points;
        p.fifteen = 1;
        p.pair = 3;
        p.run_card = 2;
        p.flush = 7;
        p.flush_starter = 2;
        p.nobs = 5;
        p.heels = 4;
    }
    check_max(odd, 48..60);
}

#[test]
fn cribbage_squares_target() {
    check(mini_cribbage("waste", false, 35), 0..16);
    check(mini_cribbage("fixed", true, 36), 16..32);
}

#[test]
fn top_or_whole() {
    let r = Rules::new(
        "mini top_or_whole",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5]),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::TopOrWhole),
        ],
        vec![DealStep::to("tableau").counts(&[3, 3, 2, 2])],
    );
    check(r, 0..40);
}

#[test]
fn empty_suit_foundations() {
    let r = Rules::new(
        "mini empty_suit",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5]),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Alternate, Dir::Up)
                .moves(MoveUnit::Top)
                .pile(PileOverride::on(&[0]).empty_suit(Suit::Spades))
                .pile(PileOverride::on(&[1]).empty_suit(Suit::Hearts)),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Top),
        ],
        vec![DealStep::to("tableau").counts(&[3, 3, 2, 2])],
    );
    check(r, 0..40);
}

#[test]
fn deal_of_base() {
    let mut step0 = DealStep::to("foundation").piles(&[0]).each(1);
    step0.set_base = true;
    let mut step1 = DealStep::to("foundation").piles(&[1]);
    step1.of_base = true;
    let r = Rules::new(
        "mini of_base",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5]),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build_rule(Build::new(BuildBy::Suit, Dir::Up).wrap())
                .empty(EmptyRule::DealtBase)
                .max_cards(5),
            GroupRules::new("cell", PileKind::Cell, 2),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build_rule(Build::new(BuildBy::Suit, Dir::Down).wrap())
                .empty(EmptyRule::DealtBaseOffset(-1))
                .moves(MoveUnit::Run),
        ],
        vec![step0, step1, DealStep::to("tableau").rest()],
    );
    check(r, 0..40);
}

#[test]
fn stock_to_multi_reserve() {
    let mut r = Rules::new(
        "mini stock to reserve",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("reserve", PileKind::Reserve, 2),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .empty(EmptyRule::None),
        ],
        vec![
            DealStep::to("tableau").each(2),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.stock = Some(StockRules::to("reserve"));
    check(r, 0..40);
}

#[test]
fn stock_skip_empty() {
    let mut r = Rules::new(
        "mini stock skip_empty",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .complete_runs()
                .build_rule(Build::new(BuildBy::Suit, Dir::Down).wrap())
                .empty(EmptyRule::Any),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build_rule(Build::new(BuildBy::Any, Dir::Down).wrap())
                .moves(MoveUnit::SuitRun),
        ],
        vec![
            DealStep::to("tableau").each(2),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau");
    st.skip_empty = true;
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn stock_face_up_removal() {
    let mut r = Rules::new(
        "mini face_up stock pyramid",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5, 6]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("discard", PileKind::Foundation, 1)
                .build(BuildBy::None, Dir::Up)
                .empty(EmptyRule::None),
            GroupRules::new("tableau", PileKind::Tableau, 6)
                .empty(EmptyRule::None)
                .moves(MoveUnit::None)
                .layout(Layout::Pyramid { rows: 3 }),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste");
    st.redeals = 1;
    st.face_up = true;
    r.stock = Some(st);
    r.removal = vec![RemovalRules::new(
        RemovalKind::PairsSum {
            total: 6,
            alone: vec![6],
        },
        &["tableau", "waste", "stock"],
        "discard",
    )];
    r.win = WinRule::Empty(vec!["tableau".into()]);
    check(r, 0..40);
}

#[test]
fn requires_rank_on_prev() {
    let mut r = Rules::new(
        "mini requires_rank_on_prev",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Diamonds], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 3)
                .build(BuildBy::Suit, Dir::Any)
                .empty(EmptyRule::Any)
                .requires_rank_on_prev(),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("tableau").each(2),
            DealStep::to("foundation").piles(&[0]).each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste");
    st.unlimited_redeals = true;
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn deal_ranks_with_count_and_suit() {
    let r = Rules::new(
        "mini deal ranks count",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]).with_copies(2),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .pile(PileOverride::on(&[0]).suit(Suit::Spades))
                .pile(PileOverride::on(&[1]).suit(Suit::Hearts)),
            GroupRules::new("foundation2", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("foundation").ranks(&[1]).each(1),
            DealStep::to("tableau").rest(),
        ],
    );
    check(r, 0..40);
}

#[test]
fn stock_tableau_redeal() {
    let mut r = Rules::new(
        "mini stock tableau redeal",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Diamonds], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 3),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau");
    st.redeals = 1;
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn match_longest_rank() {
    let mut r = Rules::new(
        "mini match_longest_rank",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Diamonds], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 3)
                .build(BuildBy::Suit, Dir::Any)
                .empty(EmptyRule::Any)
                .match_longest_rank()
                .pile(PileOverride::on(&[0]).suit(Suit::Spades))
                .pile(PileOverride::on(&[1]).suit(Suit::Hearts))
                .pile(PileOverride::on(&[2]).suit(Suit::Diamonds)),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("tableau").each(2),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste");
    st.unlimited_redeals = true;
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn empty_max_accept() {
    let r = Rules::new(
        "mini empty_max_accept",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 3),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Run)
                .empty(EmptyRule::Any)
                .empty_max_accept(1),
        ],
        vec![DealStep::to("tableau").each(3)],
    );
    check(r, 0..40);
}

#[test]
fn accept_when_stock_empty_and_empty_only() {
    let mut r = Rules::new(
        "mini stock_empty reserve",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 3),
            GroupRules::new("cell", PileKind::Cell, 1)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Run)
                .empty(EmptyRule::Any)
                .max_cards(13)
                .max_accept(13)
                .can_accept_if(Cond::All(vec![
                    Cond::Empty(Target::SelfPile),
                    Cond::Empty(Target::Stock),
                ])),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Run)
                .empty(EmptyRule::Rank(4)),
        ],
        vec![
            DealStep::to("tableau").each(2),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.stock = Some(StockRules::to("tableau"));
    check(r, 0..40);
}

#[test]
fn complete_runs_by_any_and_alternate() {
    let r = Rules::new(
        "mini complete runs alternate",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]).with_copies(2),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 4)
                .build(BuildBy::Alternate, Dir::Down)
                .complete_runs(),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::AnyFaceUp)
                .empty(EmptyRule::Any),
        ],
        vec![DealStep::to("tableau").each(4)],
    );
    check(r, 0..40);
}

#[test]
fn empty_ranks_list() {
    let r = Rules::new(
        "mini empty ranks",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 3),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Suit, Dir::Either)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Ranks(vec![1, 4])),
        ],
        vec![DealStep::to("tableau").each(3)],
    );
    check(r, 0..40);
}

#[test]
fn compact_face_up() {
    let mut r = Rules::new(
        "mini compact face up",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 3),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Run)
                .empty(EmptyRule::Rank(4))
                .compact_face_up(),
        ],
        vec![
            DealStep::to("tableau").counts(&[0, 1, 1, 1]).down(),
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.stock = Some(StockRules::to("waste"));
    check(r, 0..40);
}

#[test]
fn refill_largest_reserve() {
    let mut r = Rules::new(
        "mini refill largest",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("reserve", PileKind::Reserve, 2),
            GroupRules::new("foundation", PileKind::Foundation, 3),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Run)
                .empty(EmptyRule::Any)
                .refill_from(&["reserve", "waste"])
                .refill_largest()
                .refill_on_empty(),
        ],
        vec![
            DealStep::to("reserve").counts(&[2, 3]),
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.stock = Some(StockRules::to("waste"));
    check(r, 0..40);
}

#[test]
fn disjoint_override_foundations_and_sym_classes() {
    let mut r = Rules::new(
        "mini disjoint override foundations",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]).with_copies(2),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 8)
                .build(BuildBy::Suit, Dir::Down)
                .empty(EmptyRule::Rank(2))
                .max_cards(2)
                .pile({
                    let mut o = PileOverride::on(&[4, 5, 6, 7])
                        .build(Build::new(BuildBy::Suit, Dir::Up))
                        .empty(EmptyRule::Rank(3));
                    o.max_cards = Some(2);
                    o
                }),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .empty(EmptyRule::Any)
                .max_cards(1)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste");
    st.redeals = 1;
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn dump_pile_safe_autoplay() {
    let mut r = Rules::new(
        "mini dump pile autoplay",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 3),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Any, Dir::Any)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top)
                .max_accept(1)
                .accepts_from(&["waste"]),
        ],
        vec![DealStep::to("stock").rest().down()],
    );
    let st = StockRules::to("waste").can_deal_if(Cond::Empty(Target::AllIn("waste".into())));
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn stock_count_per_round() {
    let mut r = Rules::new(
        "mini count per round",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 3),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Run)
                .empty(EmptyRule::Any),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste");
    st.count_per_round = vec![3, 2, 1];
    st.redeals = 2;
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn stock_final_to() {
    let mut r = Rules::new(
        "mini stock final_to",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("reserve", PileKind::Reserve, 2),
            GroupRules::new("foundation", PileKind::Foundation, 3),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Suit, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any),
        ],
        vec![
            DealStep::to("tableau").each(1).down(),
            DealStep::to("tableau").each(1),
            DealStep::to("reserve").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("reserve");
    st.count = 2;
    st.final_to = Some("tableau".into());
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn stock_specific_piles() {
    let mut r = Rules::new(
        "mini stock piles",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 3),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::Run)
                .empty(EmptyRule::Any),
        ],
        vec![
            DealStep::to("tableau").each(2),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau");
    st.piles = Some(vec![0]);
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn refill_via_multi_waste() {
    let mut r = Rules::new(
        "mini multi-waste refill",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 3),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Run)
                .empty(EmptyRule::Any)
                .refill_from(&["waste", "stock"]),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste");
    st.count = 2;
    st.redeals = 1;
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn requires_prev_non_empty() {
    let mut r = Rules::new(
        "mini requires prev non empty",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 3)
                .build_rule(Build::new(BuildBy::Any, Dir::Down).wrap())
                .empty(EmptyRule::Rank(4))
                .max_cards(4)
                .can_empty_accept_if(Cond::Any(vec![
                    Cond::PileIndex { cmp: Cmp::Eq, n: 0 },
                    Cond::NonEmpty(Target::PrevPile),
                ]))
                .pile(PileOverride::on(&[1]).empty(EmptyRule::Rank(3)))
                .pile(PileOverride::on(&[2]).empty(EmptyRule::Rank(2))),
        ],
        vec![DealStep::to("stock").rest().down()],
    );
    let mut st = StockRules::to("waste");
    st.redeals = 2;
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn max_same_rank_and_one_per_suit() {
    let mut step_f = DealStep::to("foundation");
    step_f.one_per_suit = true;
    let r = Rules::new(
        "mini max same rank + one per suit",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 3)
                .build_rule(Build::new(BuildBy::Suit, Dir::Up).wrap())
                .empty(EmptyRule::Any)
                .max_cards(4),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Any, Dir::Same)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::None)
                .max_same_rank(2),
        ],
        vec![step_f, DealStep::to("tableau").rest()],
    );
    check(r, 0..40);
}

#[test]
fn card_dependent_deal_steps() {
    let mut split_step = DealStep::to("tableau").rest();
    split_step.split_on_rank = Some(4);
    split_step.divert_ranks = Some(vec![1]);
    let r = Rules::new(
        "mini split + divert deal",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 3),
            GroupRules::new("cell", PileKind::Cell, 2),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Run)
                .empty(EmptyRule::None),
        ],
        vec![split_step],
    );
    check(r, 0..40);

    // split_after + deck_last_rank: each pile ends with an ace, the last ace is dealt last.
    let mut after_step = DealStep::to("tableau").rest();
    after_step.split_on_rank = Some(1);
    after_step.split_after = true;
    let mut r_after = Rules::new(
        "mini split after + last rank",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 3),
            GroupRules::new("cell", PileKind::Cell, 1),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Suit, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::None),
        ],
        vec![after_step],
    );
    r_after.deck_last_rank = Some(1);
    {
        let g = Game::new(r_after.clone()).unwrap();
        for seed in 0..20 {
            let s = g.deal(seed);
            for p in 0..3 {
                assert_eq!(s.piles[4 + p].last().map(|c| c.rank()), Some(1));
            }
        }
    }
    check(r_after, 0..40);

    let mut drain_step = DealStep::to("tableau").each(3);
    drain_step.drain_foundations = true;
    let r2 = Rules::new(
        "mini drain deal",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 3),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::Run)
                .empty(EmptyRule::Any),
        ],
        vec![drain_step],
    );
    check(r2, 0..40);
}

#[test]
fn limit_deal_waste_max_and_min_cards() {
    let mut step_f = DealStep::to("foundation").ranks(&[1]);
    step_f.limit = Some(2);
    let mut r_limit = Rules::new(
        "mini deal limit",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 3)
                .pile(PileOverride::on(&[0]).suit(Suit::Spades))
                .pile(PileOverride::on(&[1]).suit(Suit::Hearts))
                .pile(PileOverride::on(&[2]).suit(Suit::Clubs)),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any),
        ],
        vec![step_f, DealStep::to("tableau").rest()],
    );
    r_limit.groups[0].max_cards = Some(4);
    check(r_limit, 0..40);

    let mut r_waste = Rules::new(
        "mini waste max_cards + min_cards",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1).max_cards(2),
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build_rule(Build::new(BuildBy::Any, Dir::Up).wrap())
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top)
                .min_cards(1)
                .max_cards(4),
            GroupRules::new("cell", PileKind::Cell, 1),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::None),
        ],
        vec![
            DealStep::to("foundation").each(1),
            DealStep::to("tableau").each(2),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste");
    st.count = 2;
    st.redeals = 1;
    r_waste.stock = Some(st);
    check(r_waste, 0..40);
}

#[test]
fn rotate_bottom_final_piles_and_moves_when_stock_empty() {
    let mut r_rot = Rules::new(
        "mini rotate bottom",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build_rule(Build::new(BuildBy::Suit, Dir::Either).wrap())
                .moves(MoveUnit::Top)
                .empty(EmptyRule::None),
        ],
        vec![DealStep::to("tableau").rest()],
    );
    let mut rd = RedealRules::new("tableau", RedealHow::RotateBottom);
    rd.times = 2;
    r_rot.redeal = Some(rd);
    check(r_rot, 0..40);

    let mut r_fp = Rules::new(
        "mini final_piles + moves_when_stock_empty",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .moves(MoveUnit::Top)
                .can_leave_if(Cond::Empty(Target::Stock)),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Run)
                .empty(EmptyRule::Any),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau");
    st.final_piles = Some(vec![1, 2]);
    r_fp.stock = Some(st);
    check(r_fp, 0..40);
}

#[test]
fn alt_color_and_same_color_runs() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]);
    let r_alt = Rules::new(
        "mini-alt-run",
        pack.clone(),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .complete_runs()
                .build(BuildBy::Alternate, Dir::Down),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::AltColorRun),
        ],
        vec![DealStep::to("tableau").counts(&[3, 3, 2])],
    );
    check(r_alt, 0..40);

    let r_sc = Rules::new(
        "mini-same-color-run",
        Pack::new(&[Suit::Spades, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .complete_runs()
                .build(BuildBy::SameColor, Dir::Down),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::SameColorRun),
        ],
        vec![DealStep::to("tableau").counts(&[3, 3, 2])],
    );
    check(r_sc, 0..40);
}

#[test]
fn multi_card_refill_and_stock_modes() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5]);
    // Multi-card refill + deal_per_pile + redeal_reverse.
    let mut r_per = Rules::new(
        "mini-per-pile",
        pack.clone(),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .empty(EmptyRule::None)
                .refill_from(&["stock"])
                .refill_count(2),
            GroupRules::new("cell", PileKind::Cell, 2),
            GroupRules::new("stock", PileKind::Stock, 1),
        ],
        vec![
            DealStep::to("cell").each(1),
            DealStep::to("tableau").each(2),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau");
    st.count = 2;
    st.redeals = 1;
    st.deal_per_pile = true;
    st.redeal_reverse = true;
    r_per.stock = Some(st);
    check(r_per, 0..40);

    // deal_empty_first + CountAndSpread.
    let mut r_ef = Rules::new(
        "mini-empty-first",
        pack,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 3),
            GroupRules::new("stock", PileKind::Stock, 1),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st2 = StockRules::to("tableau");
    st2.deal_empty_first = true;
    r_ef.stock = Some(st2);
    r_ef.win = WinRule::CountAndSpread {
        group: "foundation".into(),
        cards: 7,
        spread: "tableau".into(),
    };
    check(r_ef, 0..40);
}

#[test]
fn choose_base_and_empty_accepts_from() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]);
    let mut r_cb = Rules::new(
        "mini-choose-base",
        pack.clone(),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build_rule(Build::new(BuildBy::Alternate, Dir::Up).wrap())
                .empty(EmptyRule::DealtBase)
                .max_cards(4)
                .pile(PileOverride::on(&[0]).empty_suit(Suit::Spades))
                .pile(PileOverride::on(&[1]).empty_suit(Suit::Hearts)),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build_rule(Build::new(BuildBy::Alternate, Dir::Down).wrap())
                .accepts_from(&["tableau", "waste"])
                .empty_accepts_from(&["waste"]),
            GroupRules::new("reserve", PileKind::Reserve, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("stock", PileKind::Stock, 1),
        ],
        vec![
            DealStep::to("reserve").each(2),
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r_cb.stock = Some(StockRules::to("waste"));
    let mut cb = ChooseBase::from("tableau");
    cb.refill_from_stock = true;
    cb.deal_waste = true;
    r_cb.choose_base = Some(cb);
    check(r_cb, 0..40);

    // Dealt set_base with empty_suit matching.
    let mut r_sb = Rules::new(
        "mini-set-base-suit",
        pack,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build_rule(Build::new(BuildBy::Alternate, Dir::Up).wrap())
                .empty(EmptyRule::DealtBase)
                .max_cards(4)
                .pile(PileOverride::on(&[0]).empty_suit(Suit::Spades))
                .pile(PileOverride::on(&[1]).empty_suit(Suit::Hearts)),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build_rule(Build::new(BuildBy::Alternate, Dir::Down).wrap())
                .accepts_from(&["tableau", "waste"]),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("stock", PileKind::Stock, 1),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("foundation").each(1).set_base(),
            DealStep::to("waste").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r_sb.stock = Some(StockRules::to("waste"));
    check(r_sb, 0..40);
}

#[test]
fn waste_talon_with_moves_when_stock_empty_and_min_cards_override() {
    // Waste talon + moves_when_stock_empty must not enable talon compression, otherwise the
    // solver cannot deal out the stock to unlock the gated group.
    let mut r = Rules::new(
        "mini-waste-moves-when-stock-empty",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("reserve", PileKind::Reserve, 1)
                .can_leave_if(Cond::Empty(Target::Stock)),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any),
        ],
        vec![
            DealStep::to("reserve").each(2),
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.stock = Some(StockRules::to("waste"));
    check(r, 0..40);

    // Per-pile min_cards override must not collapse distinct piles into one symmetry class.
    let mut ov = PileOverride::on(&[0]);
    ov.min_cards = Some(1);
    let mut r_min = Rules::new(
        "mini-min-cards-override-sym",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any)
                .pile(ov),
        ],
        vec![DealStep::to("tableau").counts(&[2, 3, 3])],
    );
    r_min.win = WinRule::Count {
        group: "foundation".into(),
        cards: 7,
    };
    check(r_min, 0..40);
}

#[test]
fn flip_only_last_and_stock_divert_ranks() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]);

    // Reserve with flip_only_last refills tableau face-up while staying face-down until 1 card left.
    let mut r_fol = Rules::new(
        "mini-flip-only-last",
        pack.clone(),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("reserve", PileKind::Reserve, 1).flip_only_last(),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Top)
                .refill_from(&["reserve"]),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("stock", PileKind::Stock, 1),
        ],
        vec![
            DealStep::to("reserve").each(3).down(),
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r_fol.stock = Some(StockRules::to("waste"));
    check(r_fol, 0..40);

    // Stock dealing to tableau diverts Aces straight to foundations and keeps dealing to same pile.
    let mut r_div = Rules::new(
        "mini-stock-divert-ranks",
        pack,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::Top),
            GroupRules::new("stock", PileKind::Stock, 1),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau");
    st.divert_ranks = vec![1];
    r_div.stock = Some(st);
    check(r_div, 0..40);
}

#[test]
fn grid_shuffle_random_gaps_and_after_pile_final() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]);

    // Grid shuffle with random gap placement.
    let mut r_gap = Rules::new(
        "mini-grid-random-gaps",
        pack.clone(),
        vec![
            GroupRules::new("tableau", PileKind::Tableau, 8)
                .layout(Layout::Grid { columns: 4 })
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::AfterLeft { first: 2 })
                .moves(MoveUnit::Top)
                .max_cards(1),
            GroupRules::new("discard", PileKind::Reserve, 1)
                .moves(MoveUnit::None)
                .empty(EmptyRule::None),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("discard").collect(&[1]),
        ],
    );
    r_gap.redeal = Some(RedealRules::new(
        "tableau",
        RedealHow::GridShuffleRandomGaps,
    ));
    r_gap.win = WinRule::Rows {
        group: "tableau".into(),
        length: Some(3),
    };
    check(r_gap, 0..40);

    // Per-pile dynamic base rank (after_pile) + final card must come from same-index reserve.
    let mut r_ap = Rules::new(
        "mini-after-pile-final",
        pack,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build_rule(Build::new(BuildBy::Any, Dir::Up).wrap())
                .empty(EmptyRule::AfterPile {
                    group: "reserve".into(),
                    offset: 1,
                })
                .max_cards(4)
                .accepts_from(&["tableau"])
                .final_from_same_index("reserve"),
            GroupRules::new("reserve", PileKind::Reserve, 2),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::None),
            GroupRules::new("stock", PileKind::Stock, 1),
        ],
        vec![
            DealStep::to("tableau").each(1).down(),
            DealStep::to("tableau").each(1),
            DealStep::to("reserve").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r_ap.stock = Some(StockRules::to("tableau"));
    check(r_ap, 0..40);
}

#[test]
fn lock_build_dir_no_flip_refill_same_index_and_piles_per_round() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]);

    // lock_build_dir: first 2-card foundation locks direction (up or down, wrapping) for all.
    let mut r_lbd = Rules::new(
        "mini-lock-build-dir",
        pack.clone(),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build_rule(Build::new(BuildBy::Suit, Dir::Either).wrap())
                .empty(EmptyRule::DealtBase)
                .max_cards(4)
                .lock_build_dir(),
            GroupRules::new("reserve", PileKind::Reserve, 1).no_flip(),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any)
                .max_cards(1)
                .refill_from(&["reserve"]),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("stock", PileKind::Stock, 1),
        ],
        vec![
            DealStep::to("foundation").piles(&[0]).each(1).set_base(),
            DealStep::to("reserve").each(2).down(),
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste");
    st.redeals = 1;
    r_lbd.stock = Some(st);
    check(r_lbd, 0..40);

    // refill_same_index + piles_per_round (shrinking target piles across rounds).
    let mut r_well = Rules::new(
        "mini-piles-per-round",
        pack,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("reserve", PileKind::Reserve, 2),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Suit, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any)
                .refill_from(&["reserve"])
                .refill_same_index(),
            GroupRules::new("wastes", PileKind::Reserve, 2),
            GroupRules::new("stock", PileKind::Stock, 1),
        ],
        vec![
            DealStep::to("reserve").each(1),
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st2 = StockRules::to("wastes");
    st2.redeals = 1;
    st2.piles_per_round = vec![vec![0, 1], vec![0]];
    r_well.stock = Some(st2);
    check(r_well, 0..40);
}

#[test]
fn require_valid_base_and_multi_source_refill_count() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5]);
    let mut r = Rules::new(
        "mini-gallery",
        pack,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 1)
                .build(BuildBy::Any, Dir::Same)
                .empty(EmptyRule::Rank(1))
                .max_cards(2),
            GroupRules::new("gallery", PileKind::Tableau, 4)
                .build_rule(Build::new(BuildBy::Suit, Dir::Up).step(2))
                .moves(MoveUnit::Top)
                .max_cards(2)
                .max_accept(1)
                .require_valid_base()
                .pile(PileOverride::on(&[0, 1]).empty(EmptyRule::Rank(2)))
                .pile(PileOverride::on(&[2, 3]).empty(EmptyRule::Rank(3))),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Suit, Dir::Down)
                .moves(MoveUnit::Top)
                .max_accept(1)
                .refill_from(&["waste", "stock"])
                .refill_count(2),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("stock", PileKind::Stock, 1),
        ],
        vec![
            DealStep::to("gallery").each(1),
            DealStep::to("tableau").each(1),
            DealStep::to("waste").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste");
    st.auto = true;
    r.stock = Some(st);
    r.win = WinRule::Empty(vec!["stock".into(), "waste".into(), "tableau".into()]);
    check(r, 0..40);
}

#[test]
fn ribbon_replace_and_removals() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5]);

    // Relaxed ribbon with replace_on_drop + reach_both_ways + compact.
    let mut row = GroupRules::new("tableau", PileKind::Tableau, 10)
        .build(BuildBy::SuitOrRank, Dir::Any)
        .moves(MoveUnit::Top)
        .empty(EmptyRule::None)
        .max_cards(1);
    row.reach = Some(vec![1, 3]);
    row.reach_both_ways = true;
    row.replace_on_drop = Some("foundation".into());
    row.compact = true;
    let mut r_acc = Rules::new(
        "mini-relaxed-ribbon",
        pack.clone(),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 1)
                .build(BuildBy::None, Dir::Up)
                .empty(EmptyRule::None),
            row,
        ],
        vec![
            DealStep::to("tableau").piles(&[0, 1, 2]).each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau");
    st.first_empty = true;
    r_acc.stock = Some(st.clone());
    r_acc.win = WinRule::Count {
        group: "foundation".into(),
        cards: 9,
    };
    check(r_acc, 0..40);

    // ReachSuitOrRank, BetweenMatch, and ContiguousSumMultiple removals on compacting ribbons.
    for (name, kind, target_cards) in [
        (
            "mini-reach-remove",
            RemovalKind::ReachSuitOrRank {
                distances: vec![1, 3],
            },
            10u16,
        ),
        (
            "mini-between-match",
            RemovalKind::BetweenMatch { max_len: 2 },
            8u16,
        ),
        (
            "mini-contiguous-sum",
            RemovalKind::ContiguousSumMultiple {
                divisor: 5,
                max_len: 3,
            },
            10u16,
        ),
    ] {
        let mut t = GroupRules::new("tableau", PileKind::Tableau, 10)
            .empty(EmptyRule::None)
            .moves(MoveUnit::None)
            .max_cards(1);
        t.compact = true;
        let mut r = Rules::new(
            name,
            pack.clone(),
            vec![
                GroupRules::new("stock", PileKind::Stock, 1),
                GroupRules::new("foundation", PileKind::Foundation, 1)
                    .build(BuildBy::None, Dir::Up)
                    .empty(EmptyRule::None),
                t,
            ],
            vec![
                DealStep::to("tableau").piles(&[0, 1, 2]).each(1),
                DealStep::to("stock").rest().down(),
            ],
        );
        r.stock = Some(st.clone());
        r.removal = vec![RemovalRules::new(kind, &["tableau"], "foundation")];
        r.win = WinRule::Count {
            group: "foundation".into(),
            cards: target_cards,
        };
        check(r, 0..40);
    }
}

#[test]
fn neighbor_refill_nearest_and_final_split() {
    // 1) AfterNeighbor grid (2 suits x 4 ranks, 10 slots = 2 rows of 5).
    let grid_pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]);
    let mut r_nb = Rules::new(
        "mini-after-neighbor",
        grid_pack,
        vec![GroupRules::new("tableau", PileKind::Tableau, 10)
            .build(BuildBy::Suit, Dir::Up)
            .empty(EmptyRule::AfterNeighbor { first: 1 })
            .moves(MoveUnit::Top)
            .max_cards(1)
            .layout(Layout::Grid { columns: 5 })],
        vec![DealStep::to("tableau")
            .piles(&[1, 2, 3, 4, 6, 7, 8, 9])
            .each(1)],
    );
    r_nb.redeal = Some(RedealRules::new("tableau", RedealHow::GridShuffle));
    r_nb.win = WinRule::Rows {
        group: "tableau".into(),
        length: Some(4),
    };
    check(r_nb, 0..40);

    // 2) refill_nearest from face-down no-flip reserves.
    let small_pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4, 5]);
    let r_near = Rules::new(
        "mini-refill-nearest",
        small_pack.clone(),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("reserve", PileKind::Reserve, 3)
                .moves(MoveUnit::None)
                .no_flip(),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Suit, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top)
                .max_accept(1)
                .refill_from(&["reserve"])
                .refill_nearest(),
        ],
        vec![
            DealStep::to("reserve").counts(&[2, 2, 3]).down(),
            DealStep::to("tableau").each(1),
        ],
    );
    check(r_near, 0..40);

    // 3) final_split_to: deal 2 to reserves, then when 2 remain in stock deal 1 to waste and flip last stock card.
    let mut r_split = Rules::new(
        "mini-final-split",
        small_pack,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1)
                .moves(MoveUnit::Top)
                .no_flip(),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("reserve", PileKind::Reserve, 2),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Run),
        ],
        vec![
            DealStep::to("tableau").each(2),
            DealStep::to("reserve").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("reserve");
    st.final_split_to = Some("waste".into());
    r_split.stock = Some(st);
    check(r_split, 0..40);
}

#[test]
fn moves_when_empty_gates() {
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4, 5]);
    // 1) moves_when_any_empty
    let r_any = Rules::new(
        "mini-moves-when-any-empty",
        pack.clone(),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("cell", PileKind::Cell, 1)
                .can_leave_if(Cond::Empty(Target::AnyIn("reserve".into()))),
            GroupRules::new("reserve", PileKind::Reserve, 2),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Suit, Dir::Either)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("reserve").each(1),
            DealStep::to("tableau").counts(&[3, 3, 2]),
        ],
    );
    check(r_any, 0..40);

    // 2) moves_when_same_index_empty
    let r_same = Rules::new(
        "mini-moves-when-same-index-empty",
        pack.clone(),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("cell", PileKind::Cell, 2)
                .can_leave_if(Cond::Empty(Target::SameIndex("reserve".into()))),
            GroupRules::new("reserve", PileKind::Reserve, 2),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Suit, Dir::Either)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("reserve").each(1),
            DealStep::to("tableau").counts(&[3, 3, 2]),
        ],
    );
    check(r_same, 0..40);

    // 3) moves_when_slice_empty: cell i unlocks once tableau piles 2i and 2i+1 are empty.
    let r_slice = Rules::new(
        "mini-moves-when-slice-empty",
        pack.clone(),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("cell", PileKind::Cell, 2)
                .can_leave_if(Cond::Empty(Target::Slice("tableau".into()))),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Suit, Dir::Either)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top),
        ],
        vec![DealStep::to("tableau").counts(&[3, 3, 2, 2])],
    );
    check(r_slice, 0..40);
}

#[test]
fn swap_bases_and_all_full_win() {
    // 1) SwapBases::BothSingle + require_no_empty_group (2 suits x 5 ranks: A=1, 2, 3, 4, 5).
    let pack1 = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4, 5]);
    let gallery1 = GroupRules::new("gallery", PileKind::Tableau, 4)
        .build_rule(Build::new(BuildBy::Suit, Dir::Up).step(2))
        .moves(MoveUnit::Top)
        .max_accept(1)
        .require_valid_base()
        .swap_bases(SwapBases::BothSingle)
        .pile(
            PileOverride::on(&[0, 1])
                .empty(EmptyRule::Rank(2))
                .build(Build::new(BuildBy::Suit, Dir::Up).step(2)),
        )
        .pile(
            PileOverride::on(&[2, 3])
                .empty(EmptyRule::Rank(3))
                .build(Build::new(BuildBy::Suit, Dir::Up).step(2)),
        );
    let mut r1 = Rules::new(
        "mini-swap-single",
        pack1,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 1)
                .build(BuildBy::Any, Dir::Same)
                .empty(EmptyRule::Rank(1))
                .moves(MoveUnit::None)
                .max_cards(2),
            gallery1,
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("gallery").each(1),
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau");
    st.can_deal_if = Some(Cond::NonEmpty(Target::AllIn("gallery".into())));
    r1.stock = Some(st);
    r1.win = WinRule::Empty(vec!["stock".into(), "tableau".into()]);
    check(r1, 0..40);

    // 2) SwapBases::EitherPile + WinRule::AllFull (2 suits x 4 ranks: 2, 3, 4, 5).
    let pack2 = Pack::new(&[Suit::Clubs, Suit::Hearts], &[2, 3, 4, 5]);
    let gallery2 = GroupRules::new("gallery", PileKind::Tableau, 4)
        .build_rule(Build::new(BuildBy::Suit, Dir::Up).step(2))
        .moves(MoveUnit::Run)
        .max_cards(2)
        .max_accept(2)
        .refill_from(&["stock", "waste"])
        .swap_bases(SwapBases::EitherPile)
        .pile(PileOverride::on(&[0, 1]).empty(EmptyRule::Rank(2)))
        .pile(PileOverride::on(&[2, 3]).empty(EmptyRule::Rank(3)));
    let mut r2 = Rules::new(
        "mini-swap-either",
        pack2,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            gallery2,
        ],
        vec![
            DealStep::to("gallery").each(1),
            DealStep::to("waste").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st2 = StockRules::to("waste");
    st2.unlimited_redeals = true;
    r2.stock = Some(st2);
    r2.win = WinRule::AllFull {
        group: "gallery".into(),
    };
    check(r2, 0..40);
}

#[test]
fn stock_redeal_shuffle_and_final_to() {
    // 1) StockRules::redeal_shuffle (2 suits x 4 ranks = 8 cards, 2 tableau piles, 1 redeal).
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]);
    let mut r1 = Rules::new(
        "mini-redeal-shuffle",
        pack.clone(),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st1 = StockRules::to("tableau");
    st1.redeals = 1;
    st1.redeal_shuffle = true;
    r1.stock = Some(st1);
    check(r1, 0..40);

    // 2) StockRules::final_to bypassing require_no_empty (2 suits x 5 ranks = 10 cards).
    let pack2 = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4, 5]);
    let mut r2 = Rules::new(
        "mini-final-to-no-empty",
        pack2,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("reserve", PileKind::Reserve, 2)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Run),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st2 = StockRules::to("tableau");
    st2.can_deal_if = Some(Cond::Any(vec![
        Cond::StockCards { cmp: Cmp::Le, n: 2 },
        Cond::NonEmpty(Target::AllIn("tableau".into())),
    ]));
    st2.final_to = Some("reserve".into());
    r2.stock = Some(st2);
    check(r2, 0..40);
}

#[test]
fn wave3_mechanics() {
    // 1) Dir::UpAny + WinRule::Rows with custom build (2 suits x 4 ranks in 2x5 grid).
    let pack1 = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]);
    let mut r1 = Rules::new(
        "mini-up-any-rows",
        pack1,
        vec![GroupRules::new("tableau", PileKind::Tableau, 10)
            .layout(Layout::Grid { columns: 5 })
            .build(BuildBy::Suit, Dir::UpAny)
            .empty(EmptyRule::AfterLeft { first: 1 })
            .moves(MoveUnit::Top)
            .max_cards(1)],
        vec![DealStep::to("tableau")
            .piles(&[1, 2, 3, 4, 6, 7, 8, 9])
            .each(1)],
    );
    r1.win = WinRule::RowsBuilt {
        group: "tableau".into(),
        length: Some(4),
        build: Build::new(BuildBy::Suit, Dir::Up),
    };
    check(r1, 0..40);

    // 2) GroupRules::unrestricted_from (2 suits x 4 ranks, waste drops anywhere on tableau).
    let pack2 = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]);
    let mut r2 = Rules::new(
        "mini-unrestricted-from",
        pack2,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .empty(EmptyRule::Rank(4))
                .moves(MoveUnit::Top)
                .max_accept(1)
                .accepts_from(&["tableau"])
                .unrestricted_from(&["waste"]),
        ],
        vec![
            DealStep::to("waste").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r2.stock = Some(StockRules::to("waste"));
    check(r2, 0..40);

    // 3) GroupRules::lock_pile_dir + GroupRules::rank_sequence (2 copies x 1 suit x 3 ranks = 6 cards).
    let pack3 = Pack::new(&[Suit::Clubs], &[1, 2, 3]).with_copies(2);
    let mut r3 = Rules::new(
        "mini-lock-pile-and-rank-seq",
        pack3,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 1)
                .build(BuildBy::Suit, Dir::Any)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::None)
                .max_cards(6)
                .rank_sequence(&[1, 2, 3, 3, 2, 1]),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Suit, Dir::Either)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top)
                .max_accept(1)
                .lock_pile_dir(),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("waste").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r3.stock = Some(StockRules::to("waste"));
    check(r3, 0..40);

    // 4) GroupRules::supermove_complete_run (2 suits x 3 ranks = 6 cards, 0 cells, 3 columns).
    let pack4 = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3]);
    let r4 = Rules::new(
        "mini-supermove-complete",
        pack4,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Alternate, Dir::Down)
                .complete_runs(),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Supermove)
                .supermove_complete_run(),
        ],
        vec![DealStep::to("tableau").each(2)],
    );
    check(r4, 0..40);
}

#[test]
fn non_empty_max_accept_unique_suits_and_stock_restrictions() {
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]);

    // 1) GroupRules::non_empty_max_accept (runs on empty, 1 card on non-empty).
    let mut tab1 = GroupRules::new("tableau", PileKind::Tableau, 3)
        .build(BuildBy::Alternate, Dir::Down)
        .empty(EmptyRule::Any)
        .moves(MoveUnit::Run);
    tab1.non_empty_max_accept = Some(1);
    let r1 = Rules::new(
        "mini-non-empty-max-accept",
        pack.clone(),
        vec![GroupRules::new("foundation", PileKind::Foundation, 2), tab1],
        vec![DealStep::to("tableau").counts(&[3, 3, 2])],
    );
    check(r1, 0..40);

    // 2) GroupRules::unique_suits (2 foundations with different base ranks, distinct suits).
    let pack2 = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3]);
    let mut f2 = GroupRules::new("foundation", PileKind::Foundation, 2)
        .build_rule(Build::new(BuildBy::Suit, Dir::Up).wrap())
        .max_cards(3)
        .pile(PileOverride::on(&[0]).empty(EmptyRule::Rank(1)))
        .pile(PileOverride::on(&[1]).empty(EmptyRule::Rank(2)));
    f2.unique_suits = true;
    let r2 = Rules::new(
        "mini-unique-suits",
        pack2,
        vec![
            f2,
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build_rule(Build::new(BuildBy::Alternate, Dir::Down).wrap())
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Run),
        ],
        vec![DealStep::to("tableau").each(2)],
    );
    check(r2, 0..40);

    // 3) no_build_single_while_stock + refill_first_face_down.
    let mut tab3 = GroupRules::new("tableau", PileKind::Tableau, 2)
        .build(BuildBy::OtherSuit, Dir::Down)
        .empty(EmptyRule::Any)
        .moves(MoveUnit::Top)
        .refill_from(&["stock"]);
    tab3.refill_count = Some(2);
    tab3.no_build_single_while_stock = true;
    tab3.refill_first_face_down = true;
    let mut r3 = Rules::new(
        "mini-no-build-single",
        pack.clone(),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2),
            tab3,
        ],
        vec![
            DealStep::to("tableau").each(1).down(),
            DealStep::to("tableau").each(1),
            DealStep::to("waste").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r3.stock = Some(StockRules::to("waste"));
    check(r3, 0..40);

    // 4) Open-top stock accepting cards once empty (or onto face-up cards).
    let mut st_grp = GroupRules::new("stock", PileKind::Stock, 1)
        .build(BuildBy::Any, Dir::Any)
        .empty(EmptyRule::Any)
        .moves(MoveUnit::Top)
        .max_accept(1);
    st_grp.no_flip = true;
    let mut r4 = Rules::new(
        "mini-accept-on-face-down",
        pack,
        vec![
            st_grp,
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Rank(4))
                .moves(MoveUnit::Run),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r4.stock = Some(StockRules::to("tableau"));
    check(r4, 0..40);
}

#[test]
fn redeal_deal_rows_redistribute_shuffle_and_alternating() {
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3]);

    // 1) RedealHow::DealRows.
    let mut r1 = Rules::new(
        "mini-deal-rows",
        pack.clone(),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top),
        ],
        vec![DealStep::to("tableau").each(2)],
    );
    r1.redeal = Some(RedealRules::new("tableau", RedealHow::DealRows));
    check(r1, 0..40);

    // 1b) RedealHow::DealStaircase: the same gathering, dealt with each row starting a pile later.
    let mut r1b = Rules::new(
        "mini-deal-staircase",
        pack.clone(),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top),
        ],
        vec![DealStep::to("tableau").each(2)],
    );
    r1b.redeal = Some(RedealRules::new("tableau", RedealHow::DealStaircase));
    check(r1b, 0..40);

    // 1c) RedealHow::ShuffleTopUp.
    let mut r1c = Rules::new(
        "mini-shuffle-top-up",
        pack.clone(),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top),
        ],
        vec![DealStep::to("tableau").each(2)],
    );
    let mut rd1c = RedealRules::new("tableau", RedealHow::ShuffleTopUp { per_pile: 2 });
    rd1c.times = 2;
    r1c.redeal = Some(rd1c);
    check(r1c, 0..40);

    // 2) RedealHow::RedistributePile.
    let mut r2 = Rules::new(
        "mini-redistribute-pile",
        pack.clone(),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
        ],
        vec![DealStep::to("tableau").each(2)],
    );
    let mut rd2 = RedealRules::new("tableau", RedealHow::RedistributePile);
    rd2.times = 3;
    r2.redeal = Some(rd2);
    check(r2, 0..40);

    // 3) RedealHow::ShuffleRedeal.
    let mut r3 = Rules::new(
        "mini-shuffle-redeal",
        pack,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Suit, Dir::Down)
                .empty(EmptyRule::Rank(3))
                .moves(MoveUnit::AnyFaceUp),
        ],
        vec![
            DealStep::to("tableau").piles(&[1, 2]).each(1).down(),
            DealStep::to("tableau").each(1),
            DealStep::to("tableau").piles(&[0]).each(1),
        ],
    );
    r3.redeal = Some(RedealRules::new("tableau", RedealHow::ShuffleRedeal));
    check(r3, 0..40);

    // 4) StockRules::redeal_deal_all_alternating + divert_ranks.
    let pack4 = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]);
    let mut r4 = Rules::new(
        "mini-redeal-alternating",
        pack4,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Run),
        ],
        vec![
            DealStep::to("tableau").each(2),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st4 = StockRules::to("tableau");
    st4.redeals = 1;
    st4.redeal_shuffle = true;
    st4.redeal_deal_all_alternating = true;
    st4.divert_ranks = vec![1];
    r4.stock = Some(st4);
    check(r4, 0..40);
}

#[test]
fn piles_built_down_any_and_pairs_sum_same_rank() {
    // 1) Dir::DownAny + WinRule::PilesBuilt targeting a specific pile index (symmetry must be off).
    let pack1 = Pack::new(&[Suit::Hearts], &[1, 2, 3, 4]);
    let mut r1 = Rules::new(
        "mini-tower-target",
        pack1,
        vec![GroupRules::new("tableau", PileKind::Tableau, 3)
            .build(BuildBy::Any, Dir::DownAny)
            .empty(EmptyRule::Any)
            .moves(MoveUnit::Top)],
        vec![
            DealStep::to("tableau").piles(&[0]).each(2),
            DealStep::to("tableau").piles(&[1]).each(2),
        ],
    );
    r1.win = WinRule::PilesBuilt {
        group: "tableau".into(),
        length: Some(4),
        build: Some(Build::new(BuildBy::Any, Dir::Down)),
        empty: Vec::new(),
        non_empty: true,
        pile: Some(2),
        bottom: None,
    };
    check(r1, 0..40);

    // 2) WinRule::PilesBuilt across all non-empty piles with required empty stock.
    let pack2 = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3]);
    let mut r2 = Rules::new(
        "mini-piles-built",
        pack2,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::SuitRun),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r2.stock = Some(StockRules::to("tableau"));
    r2.win = WinRule::PilesBuilt {
        group: "tableau".into(),
        length: Some(3),
        build: Some(Build::new(BuildBy::Suit, Dir::Down)),
        empty: vec!["stock".into()],
        non_empty: true,
        pile: None,
        bottom: None,
    };
    check(r2, 0..40);

    // 3) RemovalKind::PairsSum with same_rank pairs + WinRule::Count.
    let pack3 = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4, 5, 6]);
    let mut r3 = Rules::new(
        "mini-pairs-sum-same-rank",
        pack3,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 1)
                .build(BuildBy::None, Dir::Up)
                .empty(EmptyRule::None)
                .moves(MoveUnit::None),
            {
                let mut t = GroupRules::new("tableau", PileKind::Tableau, 4)
                    .empty(EmptyRule::None)
                    .moves(MoveUnit::None);
                t.max_cards = Some(1);
                t.refill_from = vec!["stock".into()];
                t
            },
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r3.removal = vec![
        RemovalRules::new(
            RemovalKind::PairsSum {
                total: 5,
                alone: Vec::new(),
            },
            &["tableau"],
            "foundation",
        ),
        RemovalRules::new(
            RemovalKind::SameRankIn { ranks: vec![5, 6] },
            &["tableau"],
            "foundation",
        ),
    ];
    r3.win = WinRule::Count {
        group: "foundation".into(),
        cards: 12,
    };
    check(r3, 0..40);
}

#[test]
fn same_base_down_or_same_locked_flip_and_suit_or_same_rank() {
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3]);

    // 1) EmptyRule::SameBase on wrapping suit foundations.
    let mut f1 = GroupRules::new("foundation", PileKind::Foundation, 2)
        .build(BuildBy::Suit, Dir::Up)
        .empty(EmptyRule::SameBase)
        .max_cards(3);
    f1.build.as_mut().unwrap().wrap = true;
    let r1 = Rules::new(
        "mini-same-base",
        pack.clone(),
        vec![
            f1,
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Suit, Dir::Either)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top),
        ],
        vec![DealStep::to("tableau").each(2)],
    );
    check(r1, 0..40);

    // 2) Dir::DownOrSame + MoveUnit::TopOrWhole.
    let r2 = Rules::new(
        "mini-down-or-same",
        pack.clone(),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::DownOrSame)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::TopOrWhole),
        ],
        vec![DealStep::to("tableau").each(2)],
    );
    check(r2, 0..40);

    // 3) GroupRules::flip_when_same_index_full (reserve 0 flips when foundation 0 hits 3 cards).
    let mut res3 = GroupRules::new("reserve", PileKind::Reserve, 1);
    res3.no_flip = true;
    res3.flip_if = Some(Cond::Full(Target::SameIndex("foundation".into())));
    let r3 = Rules::new(
        "mini-locked-flip",
        pack.clone(),
        vec![
            res3,
            GroupRules::new("foundation", PileKind::Foundation, 2).max_cards(3),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Run),
        ],
        vec![
            DealStep::to("reserve").each(1).down(),
            DealStep::to("tableau").counts(&[3, 2]),
        ],
    );
    check(r3, 0..40);

    // 3b) GroupRules::flip_when_same_index_non_empty (reserve i flips when foundation i is non-empty).
    let mut res3b = GroupRules::new("reserve", PileKind::Reserve, 2);
    res3b.no_flip = true;
    res3b.flip_if = Some(Cond::NonEmpty(Target::SameIndex("foundation".into())));
    let r3b = Rules::new(
        "mini-nonempty-flip",
        pack.clone(),
        vec![
            res3b,
            GroupRules::new("foundation", PileKind::Foundation, 2).max_cards(3),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Run),
        ],
        vec![
            DealStep::to("reserve").each(1).down(),
            DealStep::to("tableau").counts(&[2, 2]),
        ],
    );
    check(r3b, 0..40);

    // 3c) GroupRules::face_down_while_same_index_non_empty (tableau i's top is hidden while cell i is occupied).
    let mut tab3c = GroupRules::new("tableau", PileKind::Tableau, 2)
        .build(BuildBy::Alternate, Dir::Down)
        .empty(EmptyRule::Any)
        .moves(MoveUnit::Run);
    tab3c.face_down_while_same_index_non_empty = Some("cell".into());
    let r3c = Rules::new(
        "mini-hide-top",
        pack.clone(),
        vec![
            GroupRules::new("cell", PileKind::Cell, 2).max_cards(1),
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .max_cards(3),
            tab3c,
        ],
        vec![DealStep::to("tableau").counts(&[3, 3])],
    );
    check(r3c, 0..40);

    // 4) RedealHow::GridShuffleEndGaps.
    let mut r4 = Rules::new(
        "mini-grid-end-gaps",
        pack.clone(),
        vec![GroupRules::new("tableau", PileKind::Tableau, 8)
            .build(BuildBy::Suit, Dir::Up)
            .empty(EmptyRule::AfterLeft { first: 1 })
            .moves(MoveUnit::Top)
            .max_cards(1)
            .layout(Layout::Grid { columns: 4 })],
        vec![DealStep::to("tableau").piles(&[0, 1, 2, 4, 5, 6]).each(1)],
    );
    r4.redeal = Some(RedealRules::new("tableau", RedealHow::GridShuffleEndGaps));
    r4.win = WinRule::Rows {
        group: "tableau".into(),
        length: Some(3),
    };
    check(r4, 0..40);

    // 5) BuildBy::SuitOrSameRank + MoveUnit::SuitRunOrSameRank + WinRule::PilesBuilt.
    let mut r5 = Rules::new(
        "mini-suit-or-same-rank",
        pack,
        vec![GroupRules::new("tableau", PileKind::Tableau, 3)
            .build(BuildBy::SuitOrSameRank, Dir::Down)
            .empty(EmptyRule::Any)
            .moves(MoveUnit::SuitRunOrSameRank)],
        vec![DealStep::to("tableau").each(2)],
    );
    r5.win = WinRule::PilesBuilt {
        group: "tableau".into(),
        length: Some(3),
        build: Some(Build::new(BuildBy::Suit, Dir::Down)),
        empty: Vec::new(),
        non_empty: true,
        pile: None,
        bottom: None,
    };
    check(r5, 0..40);
}

#[test]
fn freeze_when_built_closes_complete_piles() {
    // 2 suits x 3 ranks = 6 cards in 3 piles of at most 2: a pile of two same-rank cards is closed.
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3]);
    let mut tab = GroupRules::new("tableau", PileKind::Tableau, 4)
        .build(BuildBy::Any, Dir::Same)
        .empty(EmptyRule::Any)
        .moves(MoveUnit::Run)
        .max_cards(2);
    tab.freeze_when_built = true;
    let mut r = Rules::new(
        "mini-freeze-when-built",
        pack,
        vec![tab],
        vec![DealStep::to("tableau").counts(&[2, 2, 2, 0])],
    );
    r.win = WinRule::PilesBuilt {
        group: "tableau".into(),
        length: Some(2),
        build: Some(Build::new(BuildBy::Any, Dir::Same)),
        empty: Vec::new(),
        non_empty: false,
        pile: None,
        bottom: None,
    };
    check(r, 0..40);
}

#[test]
fn gap_ranks_break_adjacency_in_stripped_packs() {
    // Ace and 5..8 of two suits: the ace is not next to the 5.
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 5, 6, 7, 8]);
    let r = Rules::new(
        "mini-gap-ranks",
        pack,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build_rule(Build::new(BuildBy::Suit, Dir::Either).gap_ranks(&[5]))
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top),
        ],
        vec![DealStep::to("tableau").counts(&[3, 3, 2, 2])],
    );
    check(r, 0..40);
}

#[test]
fn suit_sequence_moves_only_consecutive_suit_runs() {
    // Builds on any lower card of its suit, but moves only consecutive same-suit runs.
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4, 5]);
    let mut r = Rules::new(
        "mini-suit-sequence",
        pack,
        vec![GroupRules::new("tableau", PileKind::Tableau, 4)
            .build(BuildBy::Suit, Dir::DownAny)
            .empty(EmptyRule::Any)
            .moves(MoveUnit::SuitSequence)],
        vec![DealStep::to("tableau").counts(&[3, 3, 2, 2])],
    );
    r.win = WinRule::PilesBuilt {
        group: "tableau".into(),
        length: Some(5),
        build: Some(Build::new(BuildBy::Suit, Dir::Down)),
        empty: Vec::new(),
        non_empty: false,
        pile: None,
        bottom: None,
    };
    check(r, 0..40);
}

#[test]
fn same_suit_removal_with_count_and_empty_win() {
    // 2 suits x 4 ranks: remove same-suit pairs; win when all discarded and the stock is empty.
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]);
    let mut r = Rules::new(
        "mini-same-suit",
        pack,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 1)
                .moves(MoveUnit::None)
                .max_accept(0)
                .max_cards(8),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .empty(EmptyRule::None)
                .moves(MoveUnit::None),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.stock = Some(StockRules::to("tableau"));
    r.removal = vec![RemovalRules::new(
        RemovalKind::SameSuit,
        &["tableau"],
        "foundation",
    )];
    r.win = WinRule::CountAndEmpty {
        group: "foundation".into(),
        cards: 8,
        empty: vec!["stock".into()],
    };
    check(r, 0..40);
}

#[test]
fn exclude_suit_keeps_a_suit_off_a_group() {
    // Hearts never go onto the tableau, nor does anything go onto a heart.
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]);
    let mut tab = GroupRules::new("tableau", PileKind::Tableau, 3)
        .build(BuildBy::Any, Dir::Down)
        .empty(EmptyRule::Any)
        .moves(MoveUnit::Run);
    tab.exclude_suit = Some(Suit::Hearts);
    let r = Rules::new(
        "mini-exclude-suit",
        pack,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Any)
                .max_cards(4),
            tab,
        ],
        vec![DealStep::to("tableau").counts(&[3, 3, 2])],
    );
    check(r, 0..100);
}

#[test]
fn requires_same_index_non_empty_gates_a_second_foundation_row() {
    // Rank 3 of a suit may start its own foundation only once that suit's 1-2 foundation has begun.
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3]);
    let low = GroupRules::new("low", PileKind::Foundation, 2)
        .build(BuildBy::Suit, Dir::Up)
        .empty(EmptyRule::Rank(1))
        .max_cards(2)
        .pile(PileOverride::on(&[0]).suit(Suit::Clubs))
        .pile(PileOverride::on(&[1]).suit(Suit::Hearts));
    let high = GroupRules::new("high", PileKind::Foundation, 2)
        .build(BuildBy::Suit, Dir::Up)
        .empty(EmptyRule::Rank(3))
        .max_cards(1)
        .pile(PileOverride::on(&[0]).suit(Suit::Clubs))
        .pile(PileOverride::on(&[1]).suit(Suit::Hearts))
        .can_accept_if(Cond::NonEmpty(Target::SameIndex("low".into())));
    let r = Rules::new(
        "mini-same-index-non-empty",
        pack,
        vec![
            low,
            high,
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top),
        ],
        vec![DealStep::to("tableau").counts(&[2, 2, 2])],
    );
    check(r, 0..60);
}

#[test]
fn flip_gates_open_reserve_piles_in_order() {
    // Reserve piles are dealt face down; each turns up only after the one before is empty and
    // while some tableau pile is empty.
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3]);
    let mut reserve = GroupRules::new("reserve", PileKind::Reserve, 2)
        .moves(MoveUnit::Top)
        .empty(EmptyRule::None);
    reserve.flip_if = Some(Cond::All(vec![
        Cond::Empty(Target::AnyIn("tableau".into())),
        Cond::Any(vec![
            Cond::PileIndex { cmp: Cmp::Eq, n: 0 },
            Cond::Empty(Target::PrevPile),
        ]),
    ]));
    let r = Rules::new(
        "mini-flip-gates",
        pack,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .max_cards(3),
            reserve,
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("reserve").each(2).down(),
            DealStep::to("tableau").each(1),
        ],
    );
    check(r, 0..60);
}

#[test]
fn piles_built_win_checks_the_bottom_rank() {
    // Two suits of 4 ranks built down by suit; a finished pile must start on the 4.
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]);
    let mut r = Rules::new(
        "mini-piles-bottom",
        pack,
        vec![GroupRules::new("tableau", PileKind::Tableau, 4)
            .build(BuildBy::Suit, Dir::Down)
            .empty(EmptyRule::Any)
            .moves(MoveUnit::Run)],
        vec![DealStep::to("tableau").counts(&[3, 3, 1, 1])],
    );
    r.win = WinRule::PilesBuilt {
        group: "tableau".into(),
        length: Some(4),
        build: Some(Build::new(BuildBy::Suit, Dir::Down)),
        empty: Vec::new(),
        non_empty: false,
        pile: None,
        bottom: Some(4),
    };
    check(r, 0..60);
}

#[test]
fn accept_when_same_index_empty_gates_an_upper_row() {
    // Upper piles take cards from lower piles, but a pile whose lower neighbour still holds cards
    // takes only cards from that neighbour.
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2]);
    let mut upper = GroupRules::new("upper", PileKind::Tableau, 2)
        .build(BuildBy::Any, Dir::Any)
        .empty(EmptyRule::Any)
        .moves(MoveUnit::Top)
        .accepts_from(&["lower"])
        .can_accept_if(Cond::Any(vec![
            Cond::From(Target::SameIndex("lower".into())),
            Cond::Empty(Target::SameIndex("lower".into())),
        ]));
    upper.empty_accepts_from = Some(vec!["lower".into()]);
    let r = {
        let mut r = Rules::new(
            "mini-accept-when-empty",
            pack,
            vec![
                upper,
                GroupRules::new("lower", PileKind::Tableau, 2)
                    .build(BuildBy::None, Dir::Any)
                    .empty(EmptyRule::None)
                    .moves(MoveUnit::Top),
            ],
            vec![DealStep::to("lower").counts(&[2, 2])],
        );
        r.win = WinRule::Count {
            group: "upper".into(),
            cards: 4,
        };
        r
    };
    check(r, 0..60);
}

#[test]
fn move_from_frontier_lets_only_the_end_pile_move() {
    // Cards leave only the last non-empty pile of the row.
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3]);
    let mut row = GroupRules::new("row", PileKind::Tableau, 3)
        .build(BuildBy::Suit, Dir::Down)
        .empty(EmptyRule::None)
        .moves(MoveUnit::Top);
    row.move_from_frontier = Some(Frontier::Last);
    let r = Rules::new(
        "mini-frontier",
        pack,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .max_cards(3),
            row,
        ],
        vec![DealStep::to("row").counts(&[2, 2, 2])],
    );
    check(r, 0..60);
}

#[test]
fn double_up_foundation_with_skipped_ranks() {
    // Of five ranks, positions double up as 0 -> 1 -> 3 -> 2 -> 0; the fifth is a dead end that
    // never reaches the foundation, so it is dealt past the first cards.
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4, 5]);
    let mut r = Rules::new(
        "mini-double-up",
        pack,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 1)
                .build(BuildBy::Any, Dir::DoubleUp)
                .empty(EmptyRule::Any)
                .max_cards(10),
            GroupRules::new("cell", PileKind::Reserve, 2).moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("foundation").each(1).skip_ranks(&[5]),
            DealStep::to("cell").each(1).skip_ranks(&[5]),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.stock = Some(StockRules::to("waste"));
    r.win = WinRule::Count {
        group: "foundation".into(),
        cards: 8,
    };
    check(r, 0..60);
}

#[test]
fn empty_open_after_bases_relaxes_the_empty_rule() {
    // Empty piles take only a 3 until two piles start with a 3, then anything.
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3]);
    let mut tab = GroupRules::new("tableau", PileKind::Tableau, 4)
        .build(BuildBy::Suit, Dir::Down)
        .empty(EmptyRule::Rank(3))
        .moves(MoveUnit::Run);
    tab.empty_open_after_bases = Some(2);
    let mut r = Rules::new(
        "mini-empty-open",
        pack,
        vec![tab],
        vec![DealStep::to("tableau").counts(&[2, 2, 1, 1])],
    );
    r.win = WinRule::PilesBuilt {
        group: "tableau".into(),
        length: Some(3),
        build: Some(Build::new(BuildBy::Suit, Dir::Down)),
        empty: Vec::new(),
        non_empty: false,
        pile: None,
        bottom: None,
    };
    check(r, 0..100);
}

#[test]
fn routed_deal_steps() {
    let pack = || Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]);
    let tableau = |n| {
        GroupRules::new("tableau", PileKind::Tableau, n)
            .build(BuildBy::Any, Dir::Down)
            .moves(MoveUnit::Top)
            .empty(EmptyRule::Any)
    };
    let mut by_rank = DealStep::to("reserve").rest();
    by_rank.route = Some(DealRoute::Rank { first_rank: 2 });
    check(
        Rules::new(
            "mini route by rank",
            pack(),
            vec![
                GroupRules::new("foundation", PileKind::Foundation, 3),
                GroupRules::new("reserve", PileKind::Reserve, 3),
                tableau(2),
            ],
            vec![
                DealStep::to("foundation").ranks(&[1]),
                DealStep::to("tableau").each(1),
                by_rank,
            ],
        ),
        0..40,
    );

    let mut by_suit = DealStep::to("tableau").piles(&[0, 1, 2]).rest();
    by_suit.route = Some(DealRoute::Suit);
    check(
        Rules::new(
            "mini route by suit",
            pack(),
            vec![
                GroupRules::new("foundation", PileKind::Foundation, 3),
                tableau(4),
            ],
            vec![by_suit],
        ),
        0..40,
    );

    let mut chain = DealStep::to("tableau").rest();
    chain.route = Some(DealRoute::Chain {
        rank: 4,
        to: "foundation".into(),
    });
    check(
        Rules::new(
            "mini route chain",
            pack(),
            vec![
                GroupRules::new("foundation", PileKind::Foundation, 3)
                    .build_rule(Build::new(BuildBy::Any, Dir::Up).wrap())
                    .empty(EmptyRule::Rank(4))
                    .max_cards(4),
                tableau(3),
            ],
            vec![chain],
        ),
        0..40,
    );
}

#[test]
fn elevens_style_reserves() {
    // Pairs adding up to 4 leave the rows; fours and fives (one of each) go to reserves that clear
    // themselves when full. Rows refill from the stock, only while the reserves are empty in the
    // second variant.
    let pack = || Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 3, 4, 5]);
    let build = |name: &str, gated: bool, rank_rule: u8| {
        let mut cell = GroupRules::new("cell", PileKind::Cell, 2)
            .moves(MoveUnit::None)
            .max_cards(1)
            .empty(EmptyRule::Ranks(vec![4, 5]))
            .accepts_from(&["tableau"]);
        match rank_rule {
            0 => cell.unique_ranks = true,
            1 => cell.same_suit_group = true,
            _ => cell.same_rank_group = true,
        }
        cell.clear_when_full = Some("foundation".into());
        let mut tableau = GroupRules::new("tableau", PileKind::Tableau, 4)
            .empty(EmptyRule::None)
            .moves(MoveUnit::Top)
            .refill_from(&["stock"]);
        if gated {
            tableau.refill_if = Some(Cond::Empty(Target::AllIn("cell".into())));
        }
        let mut r = Rules::new(
            name,
            pack(),
            vec![
                GroupRules::new("stock", PileKind::Stock, 1),
                cell,
                GroupRules::new("foundation", PileKind::Foundation, 1)
                    .build(BuildBy::None, Dir::Up)
                    .empty(EmptyRule::None),
                tableau,
            ],
            vec![
                DealStep::to("tableau").each(1),
                DealStep::to("stock").rest().down(),
            ],
        );
        let kind = if rank_rule == 1 {
            RemovalKind::PairsSumSameSuit { total: 4 }
        } else {
            RemovalKind::PairsSum {
                total: 4,
                alone: vec![],
            }
        };
        r.removal = vec![RemovalRules::new(kind, &["tableau"], "foundation")];
        r
    };
    check(build("mini elevens unique", false, 0), 0..40);
    check(build("mini elevens too", true, 0), 0..40);
    check(build("mini suit elevens", false, 1), 0..40);
    check(build("mini tens", true, 2), 0..40);
}

#[test]
fn stock_requires_group_empty() {
    let mut cell = GroupRules::new("cell", PileKind::Cell, 2)
        .moves(MoveUnit::None)
        .max_cards(1)
        .empty(EmptyRule::Ranks(vec![4, 5]))
        .accepts_from(&["tableau", "waste"]);
    cell.unique_ranks = true;
    cell.clear_when_full = Some("foundation".into());
    let mut r = Rules::new(
        "mini lucky number",
        Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 3, 4, 5]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            cell,
            GroupRules::new("foundation", PileKind::Foundation, 1)
                .build(BuildBy::None, Dir::Up)
                .empty(EmptyRule::None),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top)
                .refill_from(&["waste", "stock"]),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste");
    st.can_deal_if = Some(Cond::Empty(Target::AllIn("cell".into())));
    r.stock = Some(st);
    r.removal = vec![RemovalRules::new(
        RemovalKind::PairsSum {
            total: 4,
            alone: vec![],
        },
        &["tableau", "waste"],
        "foundation",
    )];
    check(r, 0..40);
}

#[test]
fn mirror_build_pairs_ranks_from_both_ends() {
    // Of five ranks the first goes on the last, the second on the fourth, the third on itself.
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4, 5]);
    let mut r = Rules::new(
        "mini-mirror",
        pack,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Mirror)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any)
                .accepts_from(&["waste"]),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.stock = Some(StockRules::to("waste"));
    r.win = WinRule::Empty(vec!["stock".into(), "waste".into()]);
    check(r, 0..60);
}

#[test]
fn reserves_clear_when_they_share_a_rank() {
    // Two reserves clear to the discard once both hold the same rank; the rows build any suit down.
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3]);
    let mut cell = GroupRules::new("cell", PileKind::Cell, 2)
        .moves(MoveUnit::None)
        .max_cards(1)
        .empty(EmptyRule::Any)
        .accepts_from(&["tableau"]);
    cell.clear_when_full = Some("foundation".into());
    cell.clear_same_rank = true;
    let r = Rules::new(
        "mini foursome",
        pack,
        vec![
            cell,
            GroupRules::new("foundation", PileKind::Foundation, 1)
                .build(BuildBy::None, Dir::Up)
                .empty(EmptyRule::None),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any),
        ],
        vec![DealStep::to("tableau").rest()],
    );
    check(r, 0..60);
}

#[test]
fn pairs_sum_other_suit_removal() {
    let mut r = Rules::new(
        "mini other suit pairs",
        Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 3]),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 1)
                .build(BuildBy::None, Dir::Up)
                .empty(EmptyRule::None),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .empty(EmptyRule::None)
                .moves(MoveUnit::None),
        ],
        vec![DealStep::to("tableau").each(1)],
    );
    r.removal = vec![RemovalRules::new(
        RemovalKind::PairsSumOtherSuit { total: 4 },
        &["tableau"],
        "foundation",
    )];
    check(r, 0..40);
}

#[test]
fn stock_skips_built_king_piles() {
    let mut r = Rules::new(
        "mini skip built kings",
        Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .moves(MoveUnit::None),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::Run)
                .empty(EmptyRule::Rank(4)),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau");
    st.skip_built_from = Some(4);
    r.stock = Some(st);
    check(r, 0..60);
}

#[test]
fn waste_feeds_foundations_and_emptied_rows() {
    // Q.C.-style: every waste card a foundation takes goes there; a move that empties a row
    // deals once from the stock, and the row takes the card if it stays in the waste.
    let mut r = mini_klondike(1, Some(1));
    r.name = "mini q.c.".into();
    r.groups[1].auto_foundation_rank = Some(0);
    r.groups[3] = r.groups[3]
        .clone()
        .empty(EmptyRule::Any)
        .build(BuildBy::Suit, Dir::Down)
        .refill_from(&["waste"])
        .refill_on_empty();
    let st = r.stock.as_mut().unwrap();
    st.auto = true;
    st.auto_for_empty = Some("tableau".into());
    check(r, 0..40);
}

#[test]
fn blind_rows_take_anything_on_a_face_down_card() {
    let mut r = mini_klondike(1, Some(1));
    r.name = "mini blind".into();
    r.groups[3].no_flip = true;
    r.groups[3].accept_on_face_down = true;
    r.groups[3].move_face_down_top = true;
    r.groups[3].empty = Some(EmptyRule::Any);
    check(r, 0..40);
}

#[test]
fn lower_rows_take_nothing_from_the_first_rows() {
    let mut r = mini_klondike(1, Some(1));
    r.name = "mini club".into();
    r.groups[3].empty = Some(EmptyRule::Any);
    r.groups[3].one_way_split = Some(1);
    r.groups[3].moves = Some(MoveUnit::Top);
    check(r, 0..40);
}

#[test]
fn base_chosen_by_the_first_foundation_play_leaves_other_moves_free() {
    let mut r = mini_klondike(1, Some(1));
    r.name = "mini nine across".into();
    r.groups[2].empty = Some(EmptyRule::DealtBase);
    r.groups[3].empty = Some(EmptyRule::DealtBaseOffset(-1));
    let mut cb = ChooseBase::from("tableau");
    cb.free_moves = true;
    r.choose_base = Some(cb);
    check(r, 0..40);
}

#[test]
fn reserves_hold_a_run_of_consecutive_ranks() {
    let mut r = mini_klondike(1, Some(1));
    r.name = "mini triple alliance".into();
    let mut res = GroupRules::new("reserve", PileKind::Reserve, 3)
        .empty(EmptyRule::Any)
        .moves(MoveUnit::None)
        .accepts_from(&["tableau"]);
    res.cyclic_ranks = true;
    res.clear_when_full = Some("foundation".into());
    r.groups.insert(4, res);
    check(r, 0..40);
}

#[test]
fn open_stock_drops_aces_by_itself() {
    let mut stock = GroupRules::new("stock", PileKind::Stock, 1).moves(MoveUnit::Top);
    stock.auto_foundation_rank = Some(1);
    let r = Rules::new(
        "mini auto aces",
        Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]),
        vec![
            stock,
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .moves(MoveUnit::None)
                .pile(PileOverride::on(&[0]).suit(Suit::Clubs))
                .pile(PileOverride::on(&[1]).suit(Suit::Hearts)),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any)
                .accepts_from(&["stock", "tableau"]),
        ],
        vec![DealStep::to("stock").rest()],
    );
    check(r, 0..40);
}

#[test]
fn reserve_flips_only_once_dealt_out() {
    let mut reserve = GroupRules::new("reserve", PileKind::Reserve, 1).moves(MoveUnit::Top);
    reserve.flip_if = Some(Cond::All(vec![
        Cond::Empty(Target::Stock),
        Cond::Empty(Target::Waste),
    ]));
    let mut r = Rules::new(
        "mini last chance",
        Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            reserve,
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .moves(MoveUnit::None)
                .pile(PileOverride::on(&[0]).suit(Suit::Clubs))
                .pile(PileOverride::on(&[1]).suit(Suit::Hearts)),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any),
        ],
        vec![
            DealStep::to("reserve").each(1).down(),
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.stock = Some(StockRules::to("waste"));
    check(r, 0..60);
}

#[test]
fn per_suit_build_steps() {
    // Hearts build down by two (wrapping), clubs by one.
    let r = Rules::new(
        "mini per-suit step",
        Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4, 5]),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build_rule(Build::new(BuildBy::Suit, Dir::Up).wrap())
                .empty(EmptyRule::Rank(1)),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build_rule(
                    Build::new(BuildBy::Suit, Dir::Down)
                        .wrap()
                        .suit_steps(&[(Suit::Hearts, 2)]),
                )
                .moves(MoveUnit::Run)
                .empty(EmptyRule::None),
        ],
        vec![DealStep::to("tableau").counts(&[4, 3, 3])],
    );
    check(r, 0..40);
}

#[test]
fn deck_first_and_last_fix_the_ends_of_the_pack() {
    let mut r = Rules::new(
        "mini fixed ends",
        Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 1),
            GroupRules::new("tableau", PileKind::Tableau, 2).moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.deck_first = vec![CardRef {
        suit: Suit::Hearts,
        rank: 3,
    }];
    r.deck_last = vec![CardRef {
        suit: Suit::Clubs,
        rank: 4,
    }];
    let g = Game::new(r).unwrap();
    for seed in 0..20 {
        let s = g.deal(seed);
        let first = s.piles[2][0];
        let last = *s.piles[0].last().unwrap();
        assert_eq!((first.suit(), first.rank()), (Suit::Hearts, 3));
        assert_eq!((last.suit(), last.rank()), (Suit::Clubs, 4));
    }
}

#[test]
fn color_split_win() {
    // Red cards in the first pile, black in the second; cards build down on any suit.
    let r = {
        let mut r = Rules::new(
            "mini color split",
            Pack::new(&[Suit::Hearts, Suit::Spades], &[1, 2, 3]),
            vec![GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::Run)
                .empty(EmptyRule::Any)],
            vec![DealStep::to("tableau").rest()],
        );
        r.win = WinRule::ColorSplit {
            group: "tableau".into(),
            red: 1,
        };
        r
    };
    check(r, 0..60);
}

#[test]
fn each_row_score_win() {
    // Swap cards around a 2x2 grid until both rows are pairs.
    let mut r = presets::poker_squares();
    r.name = "mini each row".into();
    r.pack = small(1..=2, &[Suit::Spades, Suit::Hearts], 1);
    r.groups.retain(|g| g.name == "tableau");
    r.groups[0].count = 4;
    r.groups[0].layout = Some(Layout::Grid { columns: 2 });
    r.groups[0].moves = Some(MoveUnit::Top);
    r.groups[0].accepts_from = None;
    r.groups[0].swap_bases = Some(SwapBases::BothSingle);
    r.groups[0].empty = Some(EmptyRule::Any);
    r.stock = None;
    r.deal = vec![DealStep::to("tableau").each(1)];
    r.win = WinRule::EachRowScore { at_least: 2 };
    check(r, 0..40);
}

#[test]
fn rank_distance_removal_and_limited_deals() {
    let r = {
        let mut r = Rules::new(
            "mini cheops-ish",
            Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3]),
            vec![
                GroupRules::new("stock", PileKind::Stock, 1),
                GroupRules::new("cell", PileKind::Reserve, 1).moves(MoveUnit::None),
                GroupRules::new("discard", PileKind::Foundation, 1)
                    .build(BuildBy::None, Dir::Up)
                    .empty(EmptyRule::None),
                GroupRules::new("tableau", PileKind::Tableau, 4)
                    .empty(EmptyRule::None)
                    .moves(MoveUnit::None),
            ],
            vec![
                DealStep::to("tableau").each(1),
                DealStep::to("stock").rest().down(),
            ],
        );
        let mut st = StockRules::to("cell");
        st.max_deals = Some(2);
        st.can_deal_if = Some(Cond::Empty(Target::AllIn("cell".into())));
        r.stock = Some(st);
        r.removal = vec![RemovalRules::new(
            RemovalKind::RankDistance {
                distances: vec![0, 1],
            },
            &["tableau", "cell"],
            "discard",
        )];
        r
    };
    check(r, 0..60);
}

#[test]
fn stock_skips_piles_with_a_king_run_on_top() {
    let mut r = Rules::new(
        "mini skip king runs",
        Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .moves(MoveUnit::None),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::Run)
                .empty(EmptyRule::Any),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau");
    st.skip_run_with_rank = Some(4);
    r.stock = Some(st);
    check(r, 0..60);
}

#[test]
fn separate_decks_deal_one_pack_then_the_next() {
    let mut r = Rules::new(
        "mini separate decks",
        small(1..=3, &[Suit::Clubs], 2),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 1),
            GroupRules::new("tableau", PileKind::Tableau, 1).moves(MoveUnit::Top),
        ],
        vec![DealStep::to("tableau").rest()],
    );
    r.separate_decks = true;
    let g = Game::new(r).unwrap();
    for seed in 0..20 {
        let s = g.deal(seed);
        let ranks: Vec<u8> = s.piles[1].iter().map(|c| c.rank()).collect();
        assert_eq!(ranks[..3].iter().map(|&r| r as u32).sum::<u32>(), 6);
        assert_eq!(ranks[3..].iter().map(|&r| r as u32).sum::<u32>(), 6);
        let mut a = ranks[..3].to_vec();
        a.sort();
        assert_eq!(a, vec![1, 2, 3]);
    }
}

#[test]
fn same_line_removal_and_compaction_after_the_stock_is_used() {
    // A 2x3 grid; same-rank cards in the same row or column pair off. Gaps refill from the stock and
    // close up only once it is empty.
    let mut tableau = GroupRules::new("tableau", PileKind::Tableau, 6)
        .empty(EmptyRule::None)
        .moves(MoveUnit::None)
        .refill_from(&["stock"]);
    tableau.compact = true;
    tableau.compact_if = Some(Cond::Empty(Target::Stock));
    tableau.layout = Some(Layout::Grid { columns: 3 });
    let mut r = Rules::new(
        "mini quatorze",
        Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 1)
                .build(BuildBy::None, Dir::Up)
                .empty(EmptyRule::None),
            tableau,
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut rem = RemovalRules::new(RemovalKind::SameRank, &["tableau"], "foundation");
    rem.adjacent = Some(Adjacency::SameLine);
    r.removal = vec![rem];
    check(r, 0..60);
}

#[test]
fn split_route_and_alternating_colour_deal() {
    let mut split = DealStep::to("cell").rest();
    split.limit = Some(3);
    split.route = Some(DealRoute::Split {
        rank: 1,
        to: "foundation".into(),
    });
    check(
        Rules::new(
            "mini frog deal",
            Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]),
            vec![
                GroupRules::new("foundation", PileKind::Foundation, 2)
                    .build(BuildBy::Any, Dir::Up)
                    .empty(EmptyRule::Rank(1))
                    .max_cards(4),
                GroupRules::new("cell", PileKind::Reserve, 1).moves(MoveUnit::Top),
                GroupRules::new("tableau", PileKind::Tableau, 2)
                    .build(BuildBy::Any, Dir::Down)
                    .moves(MoveUnit::Top)
                    .empty(EmptyRule::Any),
            ],
            vec![split, DealStep::to("tableau").rest()],
        ),
        0..40,
    );

    let mut alt = DealStep::to("foundation").ranks(&[1, 2]);
    alt.one_each = true;
    alt.alternate_colors = true;
    check(
        Rules::new(
            "mini colours deal",
            Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3]),
            vec![
                GroupRules::new("foundation", PileKind::Foundation, 2)
                    .build_rule(Build::new(BuildBy::Any, Dir::Up).wrap())
                    .empty(EmptyRule::None)
                    .max_cards(3),
                GroupRules::new("tableau", PileKind::Tableau, 2)
                    .build(BuildBy::Any, Dir::Down)
                    .moves(MoveUnit::Top)
                    .empty(EmptyRule::Any),
            ],
            vec![alt, DealStep::to("tableau").rest()],
        ),
        0..40,
    );
}

#[test]
fn same_rank_runs_of_a_set_length_go_to_one_foundation() {
    let mut f = GroupRules::new("foundation", PileKind::Foundation, 1)
        .build(BuildBy::Any, Dir::Same)
        .empty(EmptyRule::Any)
        .max_cards(8)
        .max_accept(2);
    f.complete_runs = true;
    f.run_len = Some(2);
    check(
        Rules::new(
            "mini simplex",
            Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]),
            vec![
                f,
                GroupRules::new("tableau", PileKind::Tableau, 4)
                    .build(BuildBy::Any, Dir::Same)
                    .moves(MoveUnit::Run)
                    .empty(EmptyRule::Any),
            ],
            vec![DealStep::to("tableau").rest()],
        ),
        0..40,
    );
}

#[test]
fn suit_cycle_builds() {
    let cycle = [Suit::Spades, Suit::Hearts, Suit::Clubs];
    check(
        Rules::new(
            "mini following",
            Pack::new(&cycle, &[1, 2, 3]),
            vec![
                GroupRules::new("foundation", PileKind::Foundation, 3)
                    .build_rule(Build::new(BuildBy::SuitCycle, Dir::Up).suit_cycle(&cycle))
                    .empty(EmptyRule::Rank(1))
                    .max_cards(3),
                GroupRules::new("tableau", PileKind::Tableau, 3)
                    .build_rule(Build::new(BuildBy::SuitCycle, Dir::Down).suit_cycle(&cycle))
                    .moves(MoveUnit::Run)
                    .empty(EmptyRule::Any),
            ],
            vec![DealStep::to("tableau").rest()],
        ),
        0..60,
    );
}

#[test]
fn suit_chain_foundation() {
    let cycle = [Suit::Clubs, Suit::Hearts];
    let mut pack = Pack::new(&cycle, &[1, 2, 3]);
    pack.copies = 2;
    check(
        Rules::new(
            "mini suit-chain",
            pack,
            vec![
                GroupRules::new("foundation", PileKind::Foundation, 1)
                    .build_rule(
                        Build::new(BuildBy::SuitChain, Dir::Up)
                            .wrap()
                            .suit_cycle(&cycle),
                    )
                    .empty(EmptyRule::Rank(1))
                    .pile(PileOverride::on(&[0]).empty_suit(Suit::Clubs))
                    .moves(MoveUnit::Top)
                    .max_cards(12),
                GroupRules::new("tableau", PileKind::Tableau, 4)
                    .build(BuildBy::Any, Dir::Down)
                    .moves(MoveUnit::Top)
                    .empty(EmptyRule::Any),
            ],
            vec![DealStep::to("tableau").rest()],
        ),
        0..40,
    );
}

#[test]
fn run_must_fit_destination_build() {
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]);
    let mut tab = GroupRules::new("tableau", PileKind::Tableau, 4)
        .build(BuildBy::Alternate, Dir::Down)
        .moves(MoveUnit::Run)
        .empty(EmptyRule::Any)
        .pile(PileOverride::on(&[2, 3]).build(Build::new(BuildBy::Alternate, Dir::Up)));
    tab.run_must_fit_build = true;
    check(
        Rules::new(
            "mini two-way-tableaux",
            pack,
            vec![
                GroupRules::new("foundation", PileKind::Foundation, 2)
                    .build(BuildBy::Suit, Dir::Up)
                    .max_cards(4),
                tab,
            ],
            vec![DealStep::to("tableau").counts(&[3, 3, 1, 1])],
        ),
        0..40,
    );
}

#[test]
fn retry_after_divert_gives_the_pile_the_next_card() {
    let mut step = DealStep::to("tableau").each(2);
    step.auto_foundation = true;
    step.retry_after_divert = true;
    check(
        Rules::new(
            "mini dieppe deal",
            Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]),
            vec![
                GroupRules::new("foundation", PileKind::Foundation, 2)
                    .build(BuildBy::Suit, Dir::Up)
                    .pile(PileOverride::on(&[0]).suit(Suit::Spades))
                    .pile(PileOverride::on(&[1]).suit(Suit::Hearts)),
                GroupRules::new("tableau", PileKind::Tableau, 2)
                    .build(BuildBy::Any, Dir::Down)
                    .moves(MoveUnit::Top)
                    .empty(EmptyRule::Any),
            ],
            vec![step, DealStep::to("tableau").rest()],
        ),
        0..40,
    );
}

#[test]
fn ring_neighbours_and_ring_runs() {
    // Six cards in a ring of eight cells: a card goes beside the previous or next rank of its
    // suit, and an ace may also follow a three of any suit.
    let mut rules = Rules::new(
        "mini maze",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3]),
        vec![GroupRules::new("tableau", PileKind::Tableau, 8)
            .build(BuildBy::Suit, Dir::Up)
            .moves(MoveUnit::Top)
            .max_cards(1)
            .empty(EmptyRule::AfterRing {
                left_extra: vec![(3, 1)],
            })],
        vec![DealStep::to("tableau").piles(&[0, 1, 2, 3, 4, 5]).each(1)],
    );
    rules.win = WinRule::RingRuns {
        group: "tableau".into(),
        runs: 2,
        length: 3,
    };
    check(rules, 0..60);
}

#[test]
fn contiguous_sum_face_ten() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 11, 12]);
    let mut t = GroupRules::new("tableau", PileKind::Tableau, 12)
        .empty(EmptyRule::None)
        .moves(MoveUnit::None)
        .max_cards(1);
    t.compact = true;
    let mut r = Rules::new(
        "mini-contiguous-sum-face-ten",
        pack,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 1)
                .build(BuildBy::None, Dir::Up)
                .empty(EmptyRule::None),
            t,
        ],
        vec![
            DealStep::to("tableau").piles(&[0, 1, 2, 3, 4, 5]).each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau");
    st.first_empty = true;
    r.stock = Some(st);
    let mut rem = RemovalRules::new(
        RemovalKind::ContiguousSumMultiple {
            divisor: 10,
            max_len: 10,
        },
        &["tableau"],
        "foundation",
    );
    rem.min_len = Some(2);
    rem.max_sum = Some(30);
    rem.face_ten = true;
    r.removal = vec![rem];
    r.win = WinRule::Count {
        group: "foundation".into(),
        cards: 12,
    };
    check(r, 0..40);
}

#[test]
fn open_next_on_rank_and_single() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5, 6]);
    let mut r = Rules::new(
        "mini-open-next-and-single",
        pack,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(6),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::None, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any)
                .accept_any_on_single()
                .can_empty_accept_if(Cond::NonEmpty(Target::SameIndex("foundation".into()))),
        ],
        vec![
            DealStep::to("tableau").piles(&[0]).each(4),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.stock = Some(StockRules::to("tableau").open_next_on_rank(6));
    check(r, 0..40);
}

#[test]
fn empty_match_suit_of() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4, 5]);
    let r = Rules::new(
        "mini-empty-match-suit-of",
        pack,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 3)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(5),
            GroupRules::new("tableau", PileKind::Tableau, 6)
                .build(BuildBy::Suit, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any)
                .empty_match_suit_of("foundation"),
        ],
        vec![DealStep::to("tableau").counts(&[3, 3, 3, 2, 2, 2])],
    );
    check(r, 0..40);
}

#[test]
fn compact_columns_and_fill_empty() {
    // 1) CompactColumns: 3x2 vertical grid with pair removal and stock refill.
    let mut r_col = Rules::new(
        "mini compact columns",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("discard", PileKind::Foundation, 1)
                .build(BuildBy::None, Dir::Up)
                .empty(EmptyRule::None),
            GroupRules::new("tableau", PileKind::Tableau, 6)
                .build(BuildBy::None, Dir::Down)
                .empty(EmptyRule::None)
                .moves(MoveUnit::None)
                .max_cards(1)
                .layout(Layout::GridVertical { columns: 2 }),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r_col.removal = vec![RemovalRules::new(
        RemovalKind::PairsSum {
            total: 6,
            alone: vec![],
        },
        &["tableau"],
        "discard",
    )];
    let mut rd_col = RedealRules::new(
        "tableau",
        RedealHow::CompactColumns {
            refill_from: Some("stock".into()),
        },
    );
    rd_col.times = 4;
    r_col.redeal = Some(rd_col);
    r_col.win = WinRule::Empty(vec!["tableau".into(), "stock".into()]);
    check(r_col, 0..40);

    // 2) FillEmpty: 3x2 grid refilled in row-major order without shifting existing cards.
    let mut r_fill = Rules::new(
        "mini fill empty",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(5),
            GroupRules::new("tableau", PileKind::Tableau, 6)
                .build(BuildBy::None, Dir::Down)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top)
                .max_cards(1)
                .layout(Layout::Grid { columns: 2 }),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut rd_fill = RedealRules::new(
        "tableau",
        RedealHow::FillEmpty {
            refill_from: "stock".into(),
        },
    );
    rd_fill.times = 6;
    r_fill.redeal = Some(rd_fill);
    check(r_fill, 0..40);
}

#[test]
fn after_neighbor_and_left_empty() {
    // 2x5 grid with AfterNeighbor { first: 0 } (no fixed base on column 0), wrapping build,
    // non-consecutive pack ranks [1, 3, 5, 7], and foundations with from_requires_left_empty.
    let mut tab = GroupRules::new("tableau", PileKind::Tableau, 10)
        .build_rule(Build::new(BuildBy::Suit, Dir::Up).wrap())
        .empty(EmptyRule::AfterNeighbor { first: 0 })
        .moves(MoveUnit::Top)
        .max_cards(1)
        .layout(Layout::Grid { columns: 5 });
    tab.row_start = Some(1);
    let mut found = GroupRules::new("foundation", PileKind::Foundation, 2)
        .build(BuildBy::Suit, Dir::Up)
        .empty(EmptyRule::Rank(1))
        .max_cards(4);
    found.can_accept_if = Some(Cond::Empty(Target::SourceLeft));
    let rules = Rules::new(
        "mini after neighbor left empty",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 3, 5, 7]),
        vec![found, tab],
        vec![DealStep::to("tableau")
            .piles(&[0, 1, 2, 3, 5, 6, 7, 8])
            .each(1)],
    );
    check(rules, 0..40);
}

#[test]
fn grid_vertical_hole_fill() {
    let mut rules = Rules::new(
        "mini grid vertical hole fill",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5, 6]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("discard", PileKind::Foundation, 1)
                .build(BuildBy::None, Dir::Up)
                .empty(EmptyRule::None),
            GroupRules::new("tableau", PileKind::Tableau, 9)
                .build(BuildBy::None, Dir::Down)
                .empty(EmptyRule::None)
                .moves(MoveUnit::None)
                .max_cards(1)
                .layout(Layout::GridVertical { columns: 3 }),
        ],
        vec![
            DealStep::to("tableau").piles(&[0, 1, 2, 3, 4, 5]).each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau");
    st.fill_grid_holes_then_row = true;
    rules.stock = Some(st);
    rules.removal = vec![RemovalRules::new(
        RemovalKind::PairsSumOtherSuit { total: 7 },
        &["tableau"],
        "discard",
    )];
    rules.win = WinRule::Empty(vec!["tableau".into(), "stock".into()]);
    check(rules, 0..40);
}

#[test]
fn grid_vertical_hole_fill_repeat() {
    let mut rules = Rules::new(
        "mini grid vertical hole fill repeat",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5, 6, 7, 8]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("discard", PileKind::Foundation, 1)
                .build(BuildBy::None, Dir::Up)
                .empty(EmptyRule::None),
            GroupRules::new("tableau", PileKind::Tableau, 12)
                .build(BuildBy::None, Dir::Down)
                .empty(EmptyRule::None)
                .moves(MoveUnit::None)
                .max_cards(1)
                .layout(Layout::GridVertical { columns: 3 }),
        ],
        vec![
            DealStep::to("tableau")
                .piles(&[0, 1, 2, 3, 4, 5, 6, 7, 8])
                .each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau");
    st.fill_grid_holes_then_row = true;
    st.fill_grid_holes_repeat = true;
    rules.stock = Some(st);
    rules.removal = vec![RemovalRules::new(
        RemovalKind::PairsSumOtherSuit { total: 9 },
        &["tableau"],
        "discard",
    )];
    rules.win = WinRule::Empty(vec!["tableau".into(), "stock".into()]);
    check(rules, 0..40);
}

#[test]
fn push_off_grid() {
    let mut tab = GroupRules::new("tableau", PileKind::Tableau, 6)
        .moves(MoveUnit::Top)
        .empty(EmptyRule::None)
        .max_cards(2)
        .layout(Layout::Grid { columns: 3 });
    tab.reach = Some(vec![1, 3]);
    tab.reach_both_ways = true;
    tab.reach_grid = true;
    tab.push_off_to = vec!["foundation".into()];
    let rules = Rules::new(
        "mini push off grid",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 3)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(4),
            tab,
        ],
        vec![
            DealStep::to("tableau").each(1).down(),
            DealStep::to("tableau").each(1),
        ],
    );
    check(rules, 0..40);
}

#[test]
fn push_off_bypasses_accept() {
    let mut tab = GroupRules::new("tableau", PileKind::Tableau, 6)
        .moves(MoveUnit::Top)
        .empty(EmptyRule::None)
        .max_cards(2)
        .layout(Layout::Grid { columns: 3 });
    tab.reach = Some(vec![1, 3]);
    tab.reach_both_ways = true;
    tab.reach_grid = true;
    tab.push_off_to = vec!["foundation".into()];
    tab.push_off_bypasses_accept = true;
    let rules = Rules::new(
        "mini push off bypass",
        Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("reserve", PileKind::Reserve, 1)
                .moves(MoveUnit::Top)
                .max_cards(1),
            GroupRules::new("foundation", PileKind::Foundation, 3)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .accepts_from(&["reserve"])
                .max_accept(0)
                .max_cards(4),
            tab,
        ],
        vec![
            DealStep::to("tableau").each(1).down(),
            DealStep::to("tableau").each(1),
        ],
    );
    let mut rules = rules;
    rules.win = WinRule::Count {
        group: "foundation".into(),
        cards: 6,
    };
    check(rules, 0..40);
}

#[test]
fn fission_grid() {
    let mut tab = GroupRules::new("tableau", PileKind::Tableau, 8)
        .build(BuildBy::Any, Dir::Down)
        .moves(MoveUnit::Run)
        .empty(EmptyRule::None)
        .layout(Layout::GridBottomOpen { columns: 2 });
    tab.fission_shift = true;
    let mut rules = Rules::new(
        "mini fission grid",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("cell", PileKind::Cell, 1)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top)
                .max_cards(1),
            tab,
        ],
        vec![DealStep::to("tableau").each(1)],
    );
    rules.win = WinRule::AllIsolated {
        group: "tableau".into(),
        empty: vec!["cell".into()],
    };
    check(rules, 0..40);
}

#[test]
fn from_pile_map_gated() {
    // 1) only_when_stock_non_empty: pile map restriction lifts once stock is empty.
    let mut f1 = GroupRules::new("foundation", PileKind::Foundation, 2)
        .build(BuildBy::Suit, Dir::Up)
        .empty(EmptyRule::Rank(1))
        .max_cards(4);
    f1.from_pile_map = Some(FromPileMap::new("tableau", &[0, 1]).only_when_stock_non_empty());
    let mut r1 = Rules::new(
        "mini from_pile_map stock gated",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            f1,
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any),
        ],
        vec![
            DealStep::to("tableau").each(2),
            DealStep::to("stock").rest().down(),
        ],
    );
    r1.stock = Some(StockRules::to("waste"));
    check(r1, 0..40);

    // 2) only_non_empty_dest: pile map restriction applies only when destination is non-empty.
    let mut f2 = GroupRules::new("foundation", PileKind::Foundation, 2)
        .build(BuildBy::Suit, Dir::Up)
        .empty(EmptyRule::Rank(1))
        .max_cards(4);
    f2.from_pile_map = Some(FromPileMap::new("tableau", &[0, 1, -1]).only_non_empty_dest());
    let r2 = Rules::new(
        "mini from_pile_map dest gated",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]),
        vec![
            f2,
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any),
        ],
        vec![DealStep::to("tableau").counts(&[3, 3, 2])],
    );
    check(r2, 0..40);
}

#[test]
fn wild_permissive_pile() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5]).with_jokers(2);
    let r = Rules::new(
        "mini-wild-permissive",
        pack,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(5),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build_rule(Build::new(BuildBy::Alternate, Dir::Down).blocked_ranks(&[1, 2]))
                .moves(MoveUnit::Run)
                .empty(EmptyRule::Rank(5))
                .wild_permissive(),
        ],
        vec![DealStep::to("tableau").each(4)],
    );
    check(r, 0..40);
}

#[test]
fn min_accept_and_after_pile_bottom() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5]);
    let mut r = Rules::new(
        "mini-min-accept-after-pile-bottom",
        pack,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(5),
            GroupRules::new("base", PileKind::Reserve, 2)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::None)
                .max_cards(1),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Run)
                .empty(EmptyRule::AfterPileBottom {
                    group: "base".into(),
                    pile: 0,
                    offset: 1,
                })
                .pile(PileOverride::on(&[1]).empty(EmptyRule::AfterPileBottom {
                    group: "base".into(),
                    pile: 1,
                    offset: -1,
                }))
                .pile(PileOverride::on(&[2]).empty(EmptyRule::ExceptRanks(vec![1, 5]))),
            GroupRules::new("pair_buf", PileKind::Tableau, 1)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::Run)
                .empty(EmptyRule::Any)
                .min_accept(2),
        ],
        vec![
            DealStep::to("base").each(1),
            DealStep::to("tableau").counts(&[3, 3, 2]),
        ],
    );
    r.safe_autoplay = true;
    check(r, 0..40);
}

#[test]
fn redeal_redistribute_reverse() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5]);
    let mut r = Rules::new(
        "mini-redeal-redistribute-reverse",
        pack,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(5),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::None),
        ],
        vec![
            DealStep::to("tableau").counts(&[2, 2, 2, 2]),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau").redeal_redistribute_reverse();
    st.redeals = 4;
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn from_pile_map_except_ranks_and_skip_full() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5]);
    let mut f = GroupRules::new("foundation", PileKind::Foundation, 2)
        .build(BuildBy::Suit, Dir::Up)
        .empty(EmptyRule::Rank(1))
        .max_cards(5);
    f.from_pile_map = Some(FromPileMap::new("tableau", &[0, 1]).except_ranks(&[1, 5]));
    let mut r = Rules::new(
        "mini-from-pile-map-except-and-skip-full",
        pack,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            f,
            GroupRules::new("reserve", PileKind::Reserve, 2)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any)
                .max_cards(1),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Any, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any),
        ],
        vec![
            DealStep::to("reserve").each(1),
            DealStep::to("tableau").each(2),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.stock = Some(StockRules::to("tableau").skip_when_same_index_full("reserve"));
    check(r, 0..40);
}

#[test]
fn requires_groups_and_from_pile_sets() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]);
    let r = Rules::new(
        "mini-requires-groups-and-pile-sets",
        pack,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 3)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(4)
                .from_pile_sets(FromPileSets::new(
                    "tableau",
                    vec![vec![0], vec![1], vec![2], vec![0, 1]],
                )),
            GroupRules::new("gate_a", PileKind::Reserve, 2)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::None)
                .max_cards(1),
            GroupRules::new("gate_b", PileKind::Reserve, 2)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::None)
                .max_cards(1),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Rank(4))
                .can_accept_if(Cond::All(vec![
                    Cond::NonEmpty(Target::SameIndex("gate_a".into())),
                    Cond::NonEmpty(Target::SameIndex("gate_b".into())),
                ])),
        ],
        vec![
            DealStep::to("gate_a").each(1),
            DealStep::to("gate_b").each(1),
            DealStep::to("tableau").counts(&[2, 2, 2, 2]),
        ],
    );
    check(r, 0..40);
}

#[test]
fn flush_at_len_and_match_depth_suit() {
    let pack = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5, 6]);
    let mut r = Rules::new(
        "mini-flush-at-len-and-match-depth-suit",
        pack,
        vec![
            GroupRules::new("discard", PileKind::Foundation, 1)
                .build(BuildBy::None, Dir::Up)
                .empty(EmptyRule::None)
                .moves(MoveUnit::None),
            GroupRules::new("reserve", PileKind::Reserve, 1)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::None),
            GroupRules::new("build_piles", PileKind::Tableau, 2)
                .build(BuildBy::Any, Dir::Up)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any)
                .match_depth_suit()
                .flush_at_len(FlushAtLen::new(3, "discard").pull_from("reserve")),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::Any),
        ],
        vec![
            DealStep::to("reserve").each(2),
            DealStep::to("tableau").counts(&[4, 3, 3]),
        ],
    );
    r.win = WinRule::Count {
        group: "discard".into(),
        cards: 6,
    };
    check(r, 0..40);
}

#[test]
fn secondary_stock_unlock() {
    let mut r = Rules::new(
        "mini secondary stock unlock",
        small(1..=5, &[Suit::Spades, Suit::Hearts], 1),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(5),
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1).moves(MoveUnit::Top),
            GroupRules::new("secondary", PileKind::Reserve, 1)
                .moves(MoveUnit::None)
                .empty(EmptyRule::None)
                .secondary_stock(
                    SecondaryStock::to("waste2")
                        .unlock_when_to_empty()
                        .stay_unlocked_below(3),
                ),
            GroupRules::new("waste2", PileKind::Reserve, 1)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Run),
        ],
        vec![
            DealStep::to("secondary").each(4).down(),
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste");
    st.redeals = 1;
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn redeal_from_groups_and_first_round_gates() {
    let mut r = Rules::new(
        "mini redeal from groups and first round gates",
        small(1..=5, &[Suit::Spades, Suit::Hearts], 1),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(5),
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1).moves(MoveUnit::Top),
            GroupRules::new("buffer", PileKind::Reserve, 2)
                .build(BuildBy::Any, Dir::Any)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top)
                .can_accept_if(Cond::Round { cmp: Cmp::Eq, n: 0 }),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top)
                .can_leave_if(Cond::CardCount {
                    target: Target::Group("foundation".into()),
                    cmp: Cmp::Ge,
                    n: 2,
                }),
        ],
        vec![
            DealStep::to("tableau").each(2),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste")
        .redeal_from_groups(&["buffer"])
        .can_deal_if(Cond::Any(vec![
            Cond::Round { cmp: Cmp::Ne, n: 0 },
            Cond::Empty(Target::AllIn("waste".into())),
        ]));
    st.redeals = 1;
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn redeal_waste_onto_group() {
    let mut r = Rules::new(
        "mini redeal waste onto group",
        small(1..=6, &[Suit::Spades, Suit::Hearts], 1),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(6),
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1).moves(MoveUnit::Top),
            GroupRules::new("buffer", PileKind::Reserve, 2)
                .build(BuildBy::Any, Dir::Any)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top)
                .max_cards(1)
                .can_accept_if(Cond::Round { cmp: Cmp::Eq, n: 0 }),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("tableau").each(3),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste")
        .redeal_from_groups(&["buffer"])
        .redeal_waste_onto_group()
        .can_deal_if(Cond::Any(vec![
            Cond::Round { cmp: Cmp::Ne, n: 0 },
            Cond::Empty(Target::AllIn("waste".into())),
        ]));
    st.redeals = 1;
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn min_accept_len_and_top_up() {
    let mut r = Rules::new(
        "mini min accept len and top up",
        small(1..=5, &[Suit::Spades, Suit::Hearts], 1),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(5),
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1).moves(MoveUnit::Top),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top)
                .can_accept_if(Cond::CardCount {
                    target: Target::SelfPile,
                    cmp: Cmp::Ge,
                    n: 2,
                }),
        ],
        vec![
            DealStep::to("tableau").counts(&[2, 1, 1]),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste").top_up_group_to("tableau", 2);
    st.redeals = 1;
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn redeal_switch_to_auto_refill() {
    let mut r = Rules::new(
        "mini redeal switch to auto refill",
        small(1..=6, &[Suit::Spades, Suit::Hearts], 1),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(6),
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1).moves(MoveUnit::Top),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Suit, Dir::Down)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("tableau").each(2),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste").redeal_switch_to_auto_refill("tableau");
    st.redeals = 1;
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn sweep_to_discard_round1() {
    let mut r = Rules::new(
        "mini sweep to discard round1",
        small(1..=6, &[Suit::Spades, Suit::Hearts], 1),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(6),
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("reserve", PileKind::Reserve, 3)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
            GroupRules::new("discard", PileKind::Reserve, 1)
                .empty(EmptyRule::None)
                .moves(MoveUnit::None),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Suit, Dir::Down)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("reserve").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("reserve").sweep_to_discard_round1("discard");
    st.redeals = 1;
    st.auto = true;
    r.stock = Some(st);
    check(r, 0..40);
}

#[test]
fn sweep_group_on_waste() {
    let mut r = Rules::new(
        "mini sweep group on waste",
        small(1..=6, &[Suit::Spades, Suit::Hearts], 1),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(6),
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1).moves(MoveUnit::Top),
            GroupRules::new("reserve", PileKind::Reserve, 3)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Suit, Dir::Down)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("tableau").each(1).down(),
            DealStep::to("tableau").each(1),
            DealStep::to("reserve").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.stock = Some(StockRules::to("waste").sweep_group_on_waste("reserve"));
    check(r, 0..40);
}

#[test]
fn pair_flush_to_suit_piles() {
    let mut pair = Build::new(BuildBy::Suit, Dir::Same);
    pair.extra_pairs = vec![(1, 11), (12, 13)];
    let mut r = Rules::new(
        "mini pair flush",
        Pack::new(
            &[Suit::Spades, Suit::Hearts],
            &[1, 6, 7, 8, 9, 10, 11, 12, 13],
        ),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1).moves(MoveUnit::Top),
            GroupRules::new("royals", PileKind::Foundation, 2)
                .build(BuildBy::None, Dir::Up)
                .empty(EmptyRule::None)
                .max_cards(2),
            GroupRules::new("sequence", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Down)
                .empty(EmptyRule::None)
                .accepts_from(&["tableau", "waste"])
                .max_cards(7),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build_rule(pair)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top)
                .max_cards(2)
                .accepts_from(&["tableau", "waste"])
                .empty_accepts_from(&["waste"])
                .refill_from(&["waste"])
                .pair_flush(PairFlush::new(&[12, 13], "royals"))
                .pair_flush(PairFlush::new(&[1, 11], "sequence").first(1)),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste");
    st.auto = true;
    r.stock = Some(st);
    check(r, 0..40);
}

/// A holding reserve that clears once its pips come to a total (or it holds the four tens and
/// courts), with rows refilled only while the reserve is empty.
#[test]
fn staging_pip_total() {
    let mut r = Rules::new(
        "mini staging pip total",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[6, 7, 8, 9, 10, 11]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("discard", PileKind::Foundation, 1)
                .build(BuildBy::None, Dir::Down)
                .empty(EmptyRule::None),
            GroupRules::new("reserve", PileKind::Reserve, 1)
                .build(BuildBy::Any, Dir::Any)
                .empty(EmptyRule::Any)
                .accepts_from(&["tableau"])
                .moves(MoveUnit::None)
                .staging(Staging::new("discard", 10, 15).court_set(&[10, 11])),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top)
                .max_cards(1)
                .refill_from(&["stock"]),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.groups[3].refill_if = Some(Cond::Empty(Target::AllIn("reserve".into())));
    let mut removal = RemovalRules::new(
        RemovalKind::PairsSum {
            total: 15,
            alone: vec![],
        },
        &["tableau"],
        "discard",
    );
    removal.exclude_ranks = vec![10, 11, 12, 13];
    r.removal = vec![removal];
    r.win = WinRule::Count {
        group: "discard".into(),
        cards: 12,
    };
    check(r, 0..40);
}

/// A holding reserve of at most four distinct ranks with at most one court, whose pips must come
/// to exactly the total by the third.
#[test]
fn staging_limits() {
    let mut r = Rules::new(
        "mini staging limits",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 8, 9, 10, 11, 12]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("discard", PileKind::Foundation, 1)
                .build(BuildBy::None, Dir::Down)
                .empty(EmptyRule::None),
            GroupRules::new("reserve", PileKind::Reserve, 1)
                .build(BuildBy::Any, Dir::Any)
                .empty(EmptyRule::Any)
                .accepts_from(&["tableau"])
                .moves(MoveUnit::None)
                .max_cards(4)
                .staging(
                    Staging::new("discard", 11, 18)
                        .pip_courts(1)
                        .distinct_ranks()
                        .max_courts(1)
                        .cap_pip_sum()
                        .exact_at_pips(3),
                ),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top)
                .max_cards(1)
                .refill_from(&["stock"]),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.groups[3].refill_if = Some(Cond::Empty(Target::AllIn("reserve".into())));
    r.removal = vec![RemovalRules::new(
        RemovalKind::PairsSum {
            total: 100,
            alone: vec![1],
        },
        &["tableau"],
        "discard",
    )];
    r.win = WinRule::Count {
        group: "discard".into(),
        cards: 4,
    };
    check(r, 0..40);
}

/// Rows play only while the draw pile is empty; the draw card must be played to a foundation, and
/// that refills the empty rows from the stock, reshuffling the discard into it if it runs dry.
#[test]
fn refill_group_on_leave_with_reshuffle() {
    let mut r = Rules::new(
        "mini refill on leave",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::DownAny)
                .empty(EmptyRule::Any)
                .accepts_from(&["tableau", "draw"]),
            GroupRules::new("draw", PileKind::Reserve, 1)
                .moves(MoveUnit::Top)
                .refill_group_on_leave(LeaveRefill::new("tableau").reshuffle_from("discard")),
            GroupRules::new("discard", PileKind::Reserve, 1)
                .build(BuildBy::Any, Dir::Any)
                .empty(EmptyRule::Any)
                .accepts_from(&["tableau"])
                .moves(MoveUnit::None),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top)
                .max_cards(1)
                .can_leave_if(Cond::Empty(Target::AnyIn("draw".into()))),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("draw");
    st.can_deal_if = Some(Cond::Empty(Target::AllIn("draw".into())));
    r.stock = Some(st);
    check(r, 0..40);
}

/// Rows dealt between two reserve piles, reserves that give up any card once the stock is gone,
/// and a final round that deals to the rows alone.
#[test]
fn bookend_deal_and_any_single_pick() {
    let mut r = Rules::new(
        "mini bookend and pick",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5, 6]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("up", PileKind::Foundation, 1)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(6),
            GroupRules::new("down", PileKind::Foundation, 1)
                .build(BuildBy::Suit, Dir::Down)
                .empty(EmptyRule::Rank(6))
                .max_cards(6),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top)
                .max_accept(0),
            GroupRules::new("reserve", PileKind::Reserve, 2)
                .moves(MoveUnit::AnySingle)
                .can_leave_if(Cond::Empty(Target::Stock)),
        ],
        vec![
            DealStep::to("reserve").piles(&[0]).each(1),
            DealStep::to("tableau").each(1),
            DealStep::to("reserve").piles(&[1]).each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau").bookend("reserve");
    st.redeals = 1;
    r.stock = Some(st);
    let g = Game::new(r.clone()).unwrap();
    let picks = (0..40u64)
        .filter(|&seed| {
            let s = g.deal(seed);
            let r = solve(&g, &s, &SolveOptions::default());
            matches!(&r.outcome, Outcome::Solved(m) if m.iter().any(|mv| matches!(mv.action, Action::Pick { .. })))
        })
        .count();
    assert!(picks > 0, "no solution uses a pick");
    check(r, 0..40);
}

// ----- Permissive jokers, joker foundations and joker bombs -------------------------------

/// Klondike where a joker may go on any tableau pile, empty or not, and anything may go on it.
#[test]
fn joker_anywhere_klondike() {
    let mut r = with_jokers(mini_klondike(1, None), 1, &[]);
    r.name += ", joker anywhere";
    r.groups[3].wild_permissive = true;
    r.groups[3].joker_anywhere = true;
    check(r.clone(), 0..40);
    let mut d3 = with_jokers(mini_klondike(3, Some(0)), 2, &[]);
    d3.name += ", joker anywhere";
    d3.groups[3].wild_permissive = true;
    d3.groups[3].joker_anywhere = true;
    check(d3, 40..80);
}

/// Freecell-like game with a separate joker-only foundation that opens once the suit
/// foundations are complete.
#[test]
fn joker_foundation_gated() {
    let mut r = with_jokers(mini_freecell(BuildBy::Alternate), 1, &[]);
    r.name += ", joker foundation";
    r.groups[2].wild_permissive = true;
    r.groups.insert(
        2,
        GroupRules::new("joker_foundation", PileKind::Foundation, 1)
            .empty(EmptyRule::Any)
            .joker_only()
            .joker_anywhere()
            .can_accept_if(Cond::Full(Target::AllIn("foundation".into()))),
    );
    check(r.clone(), 0..40);
    // Only some suit foundations are required.
    let mut some = r.clone();
    some.name += ", first two only";
    some.groups[2].can_accept_if = Some(Cond::All(vec![
        Cond::Full(Target::Pile {
            group: "foundation".into(),
            pile: 0,
        }),
        Cond::Full(Target::Pile {
            group: "foundation".into(),
            pile: 1,
        }),
    ]));
    check(some, 40..80);
}

/// Aces-up with a joker that may always be discarded; moving it away from a pile sends the
/// rest of that pile back to the stock, reshuffled.
#[test]
fn joker_bomb_aces_up() {
    let mut r = mini_aces_up();
    r.name += ", joker bomb";
    r.pack = r.pack.with_jokers(1);
    r.win = WinRule::Count {
        group: "discard".into(),
        cards: 17,
    };
    for g in &mut r.groups {
        match g.name.as_str() {
            "discard" => g.joker_anywhere = true,
            "tableau" => {
                g.joker_bomb = true;
                g.count = 3;
            }
            _ => {}
        }
    }
    check(r, 0..40);
}

// ----- Counter rules --------------------------------------------------------------------------

/// Klondike where a counter counts stock deals round three, and tableau cards may go to the
/// foundations only while it is not 1. Brute force must agree with every search strategy, which
/// also means the counter is hashed and the talon is not compressed.
#[test]
fn aux_gate_on_deals() {
    let mut r = mini_klondike(1, None);
    r.name += ", counter gate";
    r.aux = Some(
        AuxRules::new([0, 0])
            .update(
                AuxEvent::Deal,
                None,
                0,
                AuxOp::Add {
                    by: 1,
                    modulo: Some(3),
                    floor: None,
                },
            )
            .gate(
                AuxEvent::Transfer {
                    from: Some("tableau".into()),
                    to: Some("foundation".into()),
                },
                AuxCond::Counter {
                    slot: 0,
                    cmp: AuxCmp::Ne,
                    value: 1,
                },
            ),
    );
    check(r, 0..40);
}

/// A counter reset by a move, and a gate on dealing that needs it: the stock may deal only after
/// a card has gone from the waste to the tableau since the last deal (the first deal is free).
#[test]
fn aux_deal_needs_play() {
    let mut r = mini_klondike(1, None);
    r.name += ", deal needs play";
    r.aux = Some(
        AuxRules::new([1, 0])
            .update(AuxEvent::Deal, None, 0, AuxOp::Set(0))
            .update(
                AuxEvent::Transfer {
                    from: Some("waste".into()),
                    to: None,
                },
                None,
                0,
                AuxOp::Set(1),
            )
            .gate(
                AuxEvent::Deal,
                AuxCond::Any(vec![
                    AuxCond::Counter {
                        slot: 0,
                        cmp: AuxCmp::Eq,
                        value: 1,
                    },
                    AuxCond::Not(Box::new(AuxCond::AnyNonEmpty {
                        group: "waste".into(),
                    })),
                ]),
            ),
    );
    check(r, 0..40);
}

#[test]
fn aux_state_round_trip() {
    let mut r = mini_klondike(1, None);
    r.aux = Some(AuxRules::new([0, 2]).update(AuxEvent::Deal, None, 0, AuxOp::Set(5)));
    let g = Game::new(r).unwrap();
    let mut s = g.deal(3);
    assert_eq!(s.aux, [0, 2]);
    g.play(&mut s, Move::new(Action::Deal)).unwrap();
    assert_eq!(s.aux, [5, 2]);
    let d = g.state_to_data(&s);
    assert_eq!(d.aux, Some([5, 2]));
    assert_eq!(g.state_from_data(&d).unwrap(), s);
    let json = serde_json::to_string(&d).unwrap();
    assert!(json.contains("\"aux\":[5,2]"));
    // A game without counters leaves the field out.
    let g = Game::new(mini_klondike(1, None)).unwrap();
    let s = g.deal(3);
    assert!(!serde_json::to_string(&g.state_to_data(&s))
        .unwrap()
        .contains("aux"));
}

// ----- Declared-rank matching ------------------------------------------------------------------

/// A one-foundation game: each card dealt to the waste advances a declared rank round the pack,
/// the waste's top card may go to the foundation only if it matches the declared rank, a hit is
/// followed by a deal, and (when `capped`) running through the stock with no hit twice in a row
/// ends the game.
fn mini_declared_rank(capped: bool) -> Rules {
    let ranks = 4i16;
    let mut r = Rules::new(
        if capped {
            "mini declared rank"
        } else {
            "mini declared rank, unlimited"
        },
        small(1..=4, &[Suit::Spades, Suit::Hearts], 1),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 1)
                .build(BuildBy::Any, Dir::Any)
                .empty(EmptyRule::Any)
                .accepts_from(&["waste"]),
        ],
        vec![
            DealStep::to("waste").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let stock_empty = || {
        AuxCond::Not(Box::new(AuxCond::AnyNonEmpty {
            group: "stock".into(),
        }))
    };
    let hit = || AuxEvent::Transfer {
        from: Some("waste".into()),
        to: Some("foundation".into()),
    };
    let mut aux = AuxRules::new([0, 1])
        .update(
            AuxEvent::Deal,
            Some(AuxCond::Not(Box::new(stock_empty()))),
            0,
            AuxOp::Add {
                by: 1,
                modulo: Some(ranks),
                floor: None,
            },
        )
        .gate(hit(), AuxCond::RankIsCounter { slot: 0, offset: 1 });
    if capped {
        aux = aux
            .update(
                AuxEvent::Deal,
                Some(stock_empty()),
                1,
                AuxOp::Add {
                    by: 1,
                    modulo: None,
                    floor: None,
                },
            )
            .update(hit(), None, 1, AuxOp::Set(0));
        aux = aux.gate(
            AuxEvent::Deal,
            AuxCond::Not(Box::new(AuxCond::All(vec![
                stock_empty(),
                AuxCond::Counter {
                    slot: 1,
                    cmp: AuxCmp::Ge,
                    value: 2,
                },
            ]))),
        );
    }
    r.aux = Some(aux);
    let mut st = StockRules::to("waste").deal_after_play_to("foundation");
    st.unlimited_redeals = true;
    r.stock = Some(st);
    r
}

#[test]
fn declared_rank_capped() {
    check(mini_declared_rank(true), 0..40);
}

#[test]
fn declared_rank_unlimited() {
    check(mini_declared_rank(false), 0..40);
}

// ----- Counters of deals, with gated foundation play and gated refills ------------------------

fn counter_ge(slot: u8, value: i16) -> AuxCond {
    AuxCond::Counter {
        slot,
        cmp: AuxCmp::Ge,
        value,
    }
}

fn not(c: AuxCond) -> AuxCond {
    AuxCond::Not(Box::new(c))
}

/// Deals made while a reserve is empty are counted; after three such, the stock waits until
/// every reserve is filled, and a deal with all reserves full clears the count. Tableau cards
/// reach the foundations only while some reserve is empty.
fn mini_deal_counter() -> Rules {
    let mut r = Rules::new(
        "mini deal counter",
        small(1..=4, &Suit::ALL, 1),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("reserve", PileKind::Reserve, 2),
            GroupRules::new("foundation", PileKind::Foundation, 4)
                .accepts_from(&["tableau", "waste", "reserve"]),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .accepts_from(&["tableau", "waste"]),
        ],
        vec![
            DealStep::to("reserve").each(1),
            DealStep::to("tableau").each(2),
            DealStep::to("waste").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.stock = Some(StockRules::to("waste"));
    let any_empty = || AuxCond::AnyEmpty {
        group: "reserve".into(),
    };
    r.aux = Some(
        AuxRules::new([0, 0])
            .update(
                AuxEvent::Deal,
                Some(any_empty()),
                0,
                AuxOp::Add {
                    by: 1,
                    modulo: None,
                    floor: None,
                },
            )
            .update(AuxEvent::Deal, Some(not(any_empty())), 0, AuxOp::Set(0))
            .gate(
                AuxEvent::Deal,
                not(AuxCond::All(vec![counter_ge(0, 3), any_empty()])),
            )
            .gate(
                AuxEvent::Transfer {
                    from: Some("tableau".into()),
                    to: Some("foundation".into()),
                },
                any_empty(),
            ),
    );
    r
}

#[test]
fn deal_counter_gates() {
    check(mini_deal_counter(), 0..40);
}

/// The stock is also its own waste: its top card is played straight onto the (reserve-like)
/// tableau piles, which take cards only from it. Each such play counts, round three; tableau
/// cards go to the foundations only while the count is 0 or less, or once the stock is out.
/// Emptied tableau piles refill from the stock only before the first play.
fn mini_open_stock() -> Rules {
    let mut r = Rules::new(
        "mini open stock",
        small(1..=4, &[Suit::Spades, Suit::Hearts], 1),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1).moves(MoveUnit::Top),
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1)),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Any, Dir::Any)
                .accepts_from(&["stock"])
                .refill_from(&["stock"]),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest(),
        ],
    );
    r.aux = Some(
        AuxRules::new([-1, 0])
            .update(
                AuxEvent::Transfer {
                    from: Some("stock".into()),
                    to: Some("tableau".into()),
                },
                None,
                0,
                AuxOp::Add {
                    by: 1,
                    modulo: Some(3),
                    floor: Some(0),
                },
            )
            .gate(
                AuxEvent::Transfer {
                    from: Some("tableau".into()),
                    to: Some("foundation".into()),
                },
                AuxCond::Any(vec![
                    AuxCond::Counter {
                        slot: 0,
                        cmp: AuxCmp::Le,
                        value: 0,
                    },
                    not(AuxCond::AnyNonEmpty {
                        group: "stock".into(),
                    }),
                ]),
            )
            .gate(
                AuxEvent::Refill {
                    group: Some("tableau".into()),
                },
                AuxCond::Counter {
                    slot: 0,
                    cmp: AuxCmp::Eq,
                    value: -1,
                },
            ),
    );
    r
}

#[test]
fn open_stock_counter() {
    check(mini_open_stock(), 0..40);
}

// ----- Capped-total piles with a play-between-deals rule ---------------------------------------

/// Rows take up to four cards totalling exactly ten (pips count as themselves, jacks as nothing,
/// a ten lifts a low total to ten), cards leaving none; the stock deals two at a time, over and
/// over, but only once a card has been played from the waste since the last deal.
fn mini_ten_rows() -> Rules {
    let mut r = Rules::new(
        "mini ten rows",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5, 10, 11]),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Any, Dir::Any)
                .moves(MoveUnit::None)
                .max_cards(4)
                .max_accept(1)
                .accepts_from(&["waste"])
                .sum_limit(
                    SumLimit::new(10, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 0, 0, 0, 0]).lift_ranks(&[10]),
                ),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("waste").each(2),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.win = WinRule::AllFull {
        group: "tableau".into(),
    };
    let mut st = StockRules::to("waste");
    st.count = 2;
    st.unlimited_redeals = true;
    r.stock = Some(st);
    r.aux = Some(
        AuxRules::new([0, 0])
            .update(AuxEvent::Deal, None, 0, AuxOp::Set(0))
            .update(
                AuxEvent::Transfer {
                    from: Some("waste".into()),
                    to: Some("tableau".into()),
                },
                None,
                0,
                AuxOp::Set(1),
            )
            .gate(
                AuxEvent::Deal,
                not(AuxCond::All(vec![
                    AuxCond::Counter {
                        slot: 0,
                        cmp: AuxCmp::Eq,
                        value: 0,
                    },
                    AuxCond::AnyNonEmpty {
                        group: "waste".into(),
                    },
                ])),
            ),
    );
    r
}

#[test]
fn ten_rows_sum_limit() {
    check(mini_ten_rows(), 0..40);
}

// ----- Remembering the pile a card came from ---------------------------------------------------

/// Covered piles play onto a wrapping up-or-down foundation that the stock also deals to. A
/// card may not follow one taken from a pile sharing a wall (a set of piles) with it, until the
/// stock next deals.
fn mini_walls() -> Rules {
    let mut r = Rules::new(
        "mini walls",
        small(1..=5, &[Suit::Spades, Suit::Hearts], 1),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 1)
                .build_rule(Build::new(BuildBy::Any, Dir::Either).wrap())
                .empty(EmptyRule::Any)
                .accepts_from(&["tableau"]),
            GroupRules::new("tableau", PileKind::Tableau, 5)
                .empty(EmptyRule::None)
                .layout(Layout::Covers {
                    covered_by: vec![vec![3], vec![3, 4], vec![4], vec![], vec![]],
                }),
        ],
        vec![
            DealStep::to("foundation").each(1),
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.win = WinRule::Empty(vec!["tableau".into()]);
    r.stock = Some(StockRules::to("foundation"));
    r.aux = Some(
        AuxRules::new([-1, 0])
            .update(AuxEvent::Deal, None, 0, AuxOp::Set(-1))
            .update(
                AuxEvent::Transfer {
                    from: Some("tableau".into()),
                    to: Some("foundation".into()),
                },
                None,
                0,
                AuxOp::SourcePile,
            )
            .gate(
                AuxEvent::Transfer {
                    from: Some("tableau".into()),
                    to: Some("foundation".into()),
                },
                not(AuxCond::SharesSetWithSource {
                    slot: 0,
                    sets: vec![vec![0, 1, 3], vec![1, 2, 4]],
                }),
            ),
    );
    r
}

#[test]
fn walls_remember_source_pile() {
    check(mini_walls(), 0..40);
}

// ----- A once-only draw of the second card ------------------------------------------------------

/// La Belle Lucie where, once per game, the second card of a pile may be drawn out onto the
/// first foundation or pile that takes it.
#[test]
fn extract_second_once() {
    let mut r = mini_lucie();
    r.name += ", draw once";
    r.extract_second = Some(ExtractSecond::new("tableau", &["foundation", "tableau"]));
    r.aux = Some(
        AuxRules::new([0, 0])
            .update(AuxEvent::Extract, None, 0, AuxOp::Set(1))
            .gate(
                AuxEvent::Extract,
                AuxCond::Counter {
                    slot: 0,
                    cmp: AuxCmp::Eq,
                    value: 0,
                },
            ),
    );
    check(r, 0..40);
}

/// The same with no limit.
#[test]
fn extract_second_unlimited() {
    let mut r = mini_lucie();
    r.name += ", draw any time";
    r.extract_second = Some(ExtractSecond::new("tableau", &["tableau", "foundation"]));
    check(r, 0..40);
}

#[test]
fn extract_second_leaves_top_and_is_once() {
    let mut r = mini_lucie();
    r.extract_second = Some(ExtractSecond::new("tableau", &["tableau", "foundation"]));
    r.aux = Some(
        AuxRules::new([0, 0])
            .update(AuxEvent::Extract, None, 0, AuxOp::Set(1))
            .gate(
                AuxEvent::Extract,
                AuxCond::Counter {
                    slot: 0,
                    cmp: AuxCmp::Eq,
                    value: 0,
                },
            ),
    );
    let g = Game::new(r).unwrap();
    let mut seen = false;
    for seed in 0..40 {
        let mut s = g.deal(seed);
        let Some(mv) = g
            .legal_moves(&s)
            .into_iter()
            .find(|m| matches!(m.action, Action::Extract { .. }))
        else {
            continue;
        };
        let Action::Extract { from, to } = mv.action else {
            unreachable!()
        };
        let pile = s.piles[from as usize].clone();
        let (second, top) = (pile[pile.len() - 2], pile[pile.len() - 1]);
        let before = s.piles[to as usize].len();
        g.play(&mut s, mv).unwrap();
        assert_eq!(s.piles[from as usize].last(), Some(&top));
        assert_eq!(s.piles[from as usize].len(), pile.len() - 1);
        assert_eq!(s.piles[to as usize].len(), before + 1);
        assert_eq!(s.piles[to as usize].last(), Some(&second));
        assert!(g
            .legal_moves(&s)
            .iter()
            .all(|m| !matches!(m.action, Action::Extract { .. })));
        seen = true;
    }
    assert!(seen);
}

// ----- A stock that fills gaps, or reshuffles the whole table ---------------------------------

/// Rows build down in suit, kings only into gaps; the stock deals two cards to every gap, and
/// with no gap (or no stock left) gathers, reshuffles and redeals the table, twice at most.
fn mini_gap_fill_reshuffle() -> Rules {
    let mut r = Rules::new(
        "mini gap fill reshuffle",
        small(1..=5, &[Suit::Spades, Suit::Hearts], 1),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Suit, Dir::Down)
                .empty(EmptyRule::Rank(5)),
        ],
        vec![
            DealStep::to("tableau").each(2),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau").fill_empty_or_reshuffle();
    st.count = 2;
    st.redeals = 2;
    r.stock = Some(st);
    r
}

#[test]
fn gap_fill_or_reshuffle() {
    check(mini_gap_fill_reshuffle(), 0..40);
}

#[test]
fn gap_fill_or_reshuffle_counts_redeals() {
    let g = Game::new(mini_gap_fill_reshuffle()).unwrap();
    let mut s = g.deal(1);
    let t0 = g.pile_index("tableau", 0).unwrap();
    // No gap yet: a deal reshuffles the table (and the stock), and uses a redeal.
    for used in 1..=2 {
        assert!(g.can_deal(&s));
        g.play(&mut s, Move::new(Action::Deal)).unwrap();
        assert_eq!(s.redeals_used, used);
        assert!((0..3).all(|i| s.piles[t0 as usize + i].len() == 2));
        g.validate(&s).unwrap();
    }
    assert!(!g.can_deal(&s));
}

// ----- Rows that refill themselves, a stock that reshuffles after a few deals -----------------

/// Two suits; spades (and only spades) go to the foundation in any order. Each row is topped up
/// from the stock whenever a card leaves it. The stock deals a card to each row, and the deal
/// after `limit` of them first gathers the rows into the stock and reshuffles it, once.
fn mini_leave_refill(refill: bool, limit: i16) -> Rules {
    let mut rows = GroupRules::new("tableau", PileKind::Tableau, 2)
        .build(BuildBy::Any, Dir::Any)
        .empty(EmptyRule::None)
        .moves(MoveUnit::Top)
        .max_accept(0);
    rows.refill_self_on_leave = refill;
    let mut r = Rules::new(
        "mini leave refill",
        small(1..=4, &[Suit::Spades, Suit::Hearts, Suit::Clubs], 1),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 1)
                .build(BuildBy::Any, Dir::Any)
                .suit(Suit::Spades)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::None),
            rows,
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau").reshuffle_at_counter(limit);
    st.redeals = 1;
    r.stock = Some(st);
    r.win = WinRule::Count {
        group: "foundation".into(),
        cards: 4,
    };
    let at = |cmp| AuxCond::Counter {
        slot: 0,
        cmp,
        value: limit,
    };
    r.aux = Some(
        AuxRules::new([1, 0])
            .update(
                AuxEvent::Deal,
                Some(at(AuxCmp::Lt)),
                0,
                AuxOp::Add {
                    by: 1,
                    modulo: None,
                    floor: None,
                },
            )
            .update(AuxEvent::Deal, Some(at(AuxCmp::Ge)), 0, AuxOp::Set(1)),
    );
    r
}

#[test]
fn leave_refill_reshuffle() {
    check(mini_leave_refill(true, 2), 0..40);
}

#[test]
fn reshuffle_without_leave_refill() {
    check(mini_leave_refill(false, 2), 0..40);
}

#[test]
fn reshuffle_at_counter_uses_redeals() {
    let g = Game::new(mini_leave_refill(false, 1)).unwrap();
    let mut s = g.deal(1);
    // The first deal is allowed (counter 1 has been reached, so it reshuffles), once only.
    for used in 1..=1 {
        assert!(g.can_deal(&s));
        g.play(&mut s, Move::new(Action::Deal)).unwrap();
        assert_eq!(s.redeals_used, used);
        assert_eq!(s.aux[0], 1);
        g.validate(&s).unwrap();
    }
    assert!(!g.can_deal(&s));
}

// ----- Rounds of cribbage: discard to a crib, score with a starter, deal again ----------------

/// Hands of three cards (one or two of them) discard to a two-card crib. A round is scored as
/// soon as the crib is full: its cards and each hand's kept cards with the stock's top card as
/// starter. The stock deals the next round once one has been scored. Win by reaching `target`.
fn mini_rounds(two_hands: bool, target: u32) -> Rules {
    let hand = |name: &str| {
        let mut g = GroupRules::new(name, PileKind::Tableau, 3)
            .build(BuildBy::Any, Dir::Any)
            .empty(EmptyRule::None)
            .moves(MoveUnit::Top)
            .max_accept(0)
            .max_cards(1);
        g.compact = true;
        g
    };
    let mut groups = vec![
        GroupRules::new("stock", PileKind::Stock, 1),
        GroupRules::new("crib", PileKind::Cell, 2)
            .max_cards(1)
            .empty(EmptyRule::Any)
            .moves(MoveUnit::None)
            .accepts_from(if two_hands {
                &["hand", "hand2"]
            } else {
                &["hand"]
            }),
        GroupRules::new("starter", PileKind::Cell, 1)
            .max_cards(1)
            .moves(MoveUnit::None),
        GroupRules::new("discard", PileKind::Cell, 1)
            .max_cards(14)
            .moves(MoveUnit::None),
        hand("hand"),
    ];
    let mut rounds = RoundRules::new("crib", "hand", "starter", "discard");
    rounds.hand_size = 3;
    if two_hands {
        groups.push(hand("hand2"));
        rounds = rounds.second_hand("hand2", 1);
        rounds.keep = 2;
    } else {
        rounds.keep = 1;
    }
    let ranks: &[u8] = &[1, 5, 7, 8, 10, 11, 12];
    let mut r = Rules::new(
        "mini rounds",
        Pack::new(&[Suit::Spades, Suit::Hearts], ranks),
        groups,
        vec![
            DealStep::to("hand").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.stock = Some(StockRules::to("crib"));
    r.rounds = Some(rounds);
    r.auto_flip = false;
    r.win = WinRule::RoundScore { at_least: target };
    r
}

#[test]
fn rounds_one_hand() {
    check(mini_rounds(false, 11), 0..40);
}

#[test]
fn rounds_two_hands() {
    check(mini_rounds(true, 15), 0..40);
}

#[test]
fn rounds_score_sweep_and_deal() {
    let g = Game::new(mini_rounds(false, 1000)).unwrap();
    let mut s = g.deal(3);
    let pile = |s: &State, name: &str| s.piles[g.pile_index(name, 0).unwrap() as usize].len();
    assert!(!g.can_deal(&s));
    // Two cards into the crib scores the round and turns the starter.
    for _ in 0..2 {
        let m = g
            .legal_moves(&s)
            .into_iter()
            .find(|m| matches!(m.action, Action::Transfer { .. }))
            .unwrap();
        g.play(&mut s, m).unwrap();
    }
    assert_eq!(pile(&s, "starter"), 1);
    assert!(!g.is_won(&s));
    let total = s.aux[0];
    assert!(total >= 0);
    g.validate(&s).unwrap();
    // The next deal sweeps the round away, keeping the total.
    assert!(g.can_deal(&s));
    g.play(&mut s, Move::new(Action::Deal)).unwrap();
    assert_eq!(pile(&s, "discard"), 4);
    assert_eq!(pile(&s, "starter"), 0);
    assert_eq!(pile(&s, "stock"), 14 - 3 - 1 - 3);
    assert_eq!(s.aux[0], total);
    g.validate(&s).unwrap();
}

// ----- Rows refilled from a reserve, aces set aside, reshuffling redeals ----------------------

/// Two packs, rows build up or down in suit, the cards left over after the deal sit face down in
/// a reserve. An emptied row is refilled with three cards from it, and the table plus the
/// reserve may be reshuffled and dealt out again (aces going straight to the foundations).
fn mini_reserve_fan() -> Rules {
    let mut deal_rows = DealStep::to("tableau").each(2);
    deal_rows.divert_ranks = Some(vec![1]);
    let mut r = Rules::new(
        "mini reserve fan",
        small(1..=5, &[Suit::Spades, Suit::Hearts], 2),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 4),
            GroupRules::new("reserve", PileKind::Reserve, 1)
                .moves(MoveUnit::None)
                .max_cards(40)
                .accepts_from(&[])
                .no_flip(),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Suit, Dir::Either)
                .empty(EmptyRule::None)
                .refill_from(&["reserve"])
                .refill_count(3)
                .refill_divert_ranks(&[1]),
        ],
        vec![deal_rows, DealStep::to("reserve").rest().down()],
    );
    r.redeal = Some(RedealRules::new(
        "tableau",
        RedealHow::ShuffleFill {
            per_pile: 3,
            reserve: "reserve".into(),
            divert_ranks: vec![1],
        },
    ));
    r.redeal.as_mut().unwrap().times = 2;
    r
}

#[test]
fn reserve_fan_refill_and_redeal() {
    check(mini_reserve_fan(), 0..40);
}

#[test]
fn reserve_fan_redeal_fills_rows_and_keeps_aces_out() {
    let g = Game::new(mini_reserve_fan()).unwrap();
    let mut s = g.deal(2);
    g.play(&mut s, Move::new(Action::Deal)).unwrap();
    g.validate(&s).unwrap();
    assert_eq!(s.redeals_used, 1);
    let t0 = g.pile_index("tableau", 0).unwrap() as usize;
    for i in 0..4 {
        let row = &s.piles[t0 + i];
        assert_eq!(row.len(), 3);
        assert!(row.iter().all(|c| c.rank() != 1 && c.is_face_up()));
    }
    let r = g.pile_index("reserve", 0).unwrap() as usize;
    assert!(s.piles[r].iter().all(|c| !c.is_face_up()));
}

#[test]
fn stock_deal_down_then_up() {
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4, 5]);
    let mut r = Rules::new(
        "mini-deal-down-then-up",
        pack,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2).max_cards(5),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::AnyFaceUp),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut stock = StockRules::to("tableau");
    stock.count = 2;
    stock.deal_down_then_up = true;
    r.stock = Some(stock);
    let g = Game::new(r.clone()).unwrap();
    let mut s = g.deal(0);
    g.play(&mut s, Move::new(Action::Deal)).unwrap();
    let t0 = g.pile_index("tableau", 0).unwrap() as usize;
    for i in 0..2 {
        assert_eq!(s.piles[t0 + i].len(), 3);
        assert!(s.piles[t0 + i][0].is_face_up());
        assert!(!s.piles[t0 + i][1].is_face_up());
        assert!(s.piles[t0 + i][2].is_face_up());
    }
    check(r, 0..40);
}

#[test]
fn group_no_jokers() {
    let mut pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3]);
    pack.jokers = 1;
    let mut tab = GroupRules::new("tableau", PileKind::Tableau, 3)
        .build(BuildBy::Alternate, Dir::Down)
        .empty(EmptyRule::Any)
        .moves(MoveUnit::Top)
        .no_jokers();
    tab.wild = Some(false);
    let jf = GroupRules::new("foundation2", PileKind::Foundation, 1)
        .empty(EmptyRule::Any)
        .joker_only()
        .joker_anywhere()
        .can_accept_if(Cond::Full(Target::Pile {
            group: "foundation".into(),
            pile: 0,
        }));
    let mut r = Rules::new(
        "mini-no-jokers",
        pack,
        vec![
            GroupRules::new("cell", PileKind::Cell, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2).max_cards(3),
            jf,
            tab,
        ],
        vec![DealStep::to("tableau").counts(&[3, 2, 2])],
    );
    r.win = WinRule::CountAndEmpty {
        group: "foundation2".into(),
        cards: 1,
        empty: vec!["tableau".into(), "cell".into()],
    };
    check(r, 0..40);
}

#[test]
fn stock_drop_to_before_deal() {
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4]);
    let mut r = Rules::new(
        "mini-drop-before-deal",
        pack,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("reserve", PileKind::Reserve, 2),
            GroupRules::new("foundation", PileKind::Foundation, 2).max_cards(4),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Run),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("reserve").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut stock = StockRules::to("reserve");
    stock.drop_to_before_deal = Some("tableau".into());
    r.stock = Some(stock);
    let g = Game::new(r.clone()).unwrap();
    let mut s = g.deal(0);
    let r0 = g.pile_index("reserve", 0).unwrap() as usize;
    let t0 = g.pile_index("tableau", 0).unwrap() as usize;
    let prev_r0 = s.piles[r0][0];
    let prev_r1 = s.piles[r0 + 1][0];
    g.play(&mut s, Move::new(Action::Deal)).unwrap();
    assert_eq!(s.piles[t0].last().copied(), Some(prev_r0));
    assert_eq!(s.piles[t0 + 1].last().copied(), Some(prev_r1));
    assert_eq!(s.piles[r0].len(), 1);
    assert_eq!(s.piles[r0 + 1].len(), 1);
    check(r, 0..40);
}

#[test]
fn spill_when_hollow() {
    let pack = Pack::new(&[Suit::Clubs, Suit::Hearts], &[1, 2, 3, 4, 5, 6]);
    let mut tab = GroupRules::new("tableau", PileKind::Tableau, 3)
        .build(BuildBy::Any, Dir::Down)
        .empty(EmptyRule::None)
        .moves(MoveUnit::Run)
        .no_flip();
    tab.spill_when_hollow = true;
    let r = Rules::new(
        "mini-spill-when-hollow",
        pack,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(6),
            tab,
        ],
        vec![
            DealStep::to("tableau").each(2).down(),
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let g = Game::new(r.clone()).unwrap();
    let st = g.pile_index("stock", 0).unwrap() as usize;
    let t0 = g.pile_index("tableau", 0).unwrap() as usize;
    let mut spilled = false;
    for seed in 0..40 {
        let s = g.deal(seed);
        for mv in g.legal_moves(&s) {
            let Action::Transfer { from, .. } = mv.action else {
                continue;
            };
            let f = from as usize;
            let mut s2 = s.clone();
            g.play(&mut s2, mv).unwrap();
            if (t0..t0 + 3).contains(&f) && s2.piles[st].is_empty() && !s.piles[st].is_empty() {
                assert_eq!(s2.piles[f].len(), 3);
                assert!(s2.piles[f][..2].iter().all(|c| !c.is_face_up()));
                assert!(s2.piles[f][2].is_face_up());
                spilled = true;
            }
        }
    }
    assert!(spilled, "the spill never happened");
    check(r, 0..40);
}

// ----- Step-2 rows, aces only on aces, two kinds of completed set ---------------------------

/// Rows build down by two ranks in any suit, an ace goes only on an ace (never on a three), a
/// run leaves a row only if it is one suit stepping by two, or aces of one colour. Two-card step-2
/// suit runs and two same-colour aces go to separate foundations.
fn mini_step_two() -> Rules {
    let mut r = presets::spider(2);
    r.name = "mini step-two".into();
    r.pack = small(1..=5, &Suit::ALL, 1);
    let mut by_suit = Build::new(BuildBy::Suit, Dir::Down).step(2);
    by_suit.not_over = vec![(3, 1)];
    let mut aces = Build::new(BuildBy::SameColor, Dir::Same);
    aces.blocked_ranks = vec![2, 3, 4, 5];
    let mut build = Build::new(BuildBy::Any, Dir::Down).step(2);
    build.extra_over = vec![(1, 1)];
    build.not_over = vec![(3, 1)];
    let mut sets = GroupRules::new("sets", PileKind::Foundation, 8)
        .complete_runs()
        .build_rule(Build::new(BuildBy::Suit, Dir::Down).step(2))
        .max_cards(2);
    sets.run_len = Some(2);
    let mut ace_sets = GroupRules::new("ace sets", PileKind::Foundation, 2)
        .complete_runs()
        .build_rule(Build::new(BuildBy::SameColor, Dir::Same))
        .max_cards(2);
    ace_sets.run_len = Some(2);
    let mut tab = GroupRules::new("tableau", PileKind::Tableau, 4)
        .build_rule(build)
        .moves(MoveUnit::Run)
        .empty(EmptyRule::Any);
    tab.move_runs_by = vec![by_suit, aces];
    r.groups = vec![r.groups.remove(0), sets, ace_sets, tab];
    r.deal = vec![
        DealStep::to("tableau").each(2).down(),
        DealStep::to("tableau").each(1),
        DealStep::to("stock").rest().down(),
    ];
    r
}

#[test]
fn step_two_rows_with_aces() {
    check(mini_step_two(), 0..40);
}

/// Each new field changes what can be played: clearing it gives different legal moves.
#[test]
fn step_two_fields_each_matter() {
    let base = Game::new(mini_step_two()).unwrap();
    type Edit = fn(&mut Rules);
    let variants: [(&str, Edit); 2] = [
        ("not_over", |r| {
            r.groups[3].build.as_mut().unwrap().not_over.clear()
        }),
        ("move_runs_by", |r| r.groups[3].move_runs_by.clear()),
    ];
    for (name, edit) in variants {
        let mut r = mini_step_two();
        edit(&mut r);
        let alt = Game::new(r).unwrap();
        let differs = (0..40).any(|seed| {
            let mut s = base.deal(seed);
            // Look past the first row too, once the stock has been dealt.
            let mut seen = vec![base.legal_moves(&s)];
            if let Some(d) = base
                .legal_moves(&s)
                .into_iter()
                .find(|m| matches!(m.action, Action::Deal))
            {
                base.play(&mut s, d).unwrap();
                seen.push(base.legal_moves(&s));
            }
            let mut t = alt.deal(seed);
            let mut seen_alt = vec![alt.legal_moves(&t)];
            if let Some(d) = alt
                .legal_moves(&t)
                .into_iter()
                .find(|m| matches!(m.action, Action::Deal))
            {
                alt.play(&mut t, d).unwrap();
                seen_alt.push(alt.legal_moves(&t));
            }
            seen != seen_alt
        });
        assert!(differs, "{name} never changes the legal moves");
    }
}

// ----- A fan: the stock opens the pile its card names ---------------------------------------

/// Four row piles (one per rank) hold the dealt cards; the stock turns its top card up onto the
/// first fan slot and spreads the pile of that card's rank over the other slots, putting the
/// fan back first. Some dealt cards send others from the pack to the stock. With the stock out,
/// the rows are gathered and dealt again, twice at most.
fn mini_fan(copies: u8, redeals: u32, fan_slots: u16, rounds: u16, closed: bool) -> Rules {
    let mut r = Rules::new(
        "mini fan",
        small(1..=4, &[Suit::Spades, Suit::Hearts], copies),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 2 * u16::from(copies)),
            GroupRules::new("row", PileKind::Tableau, 4)
                .empty(EmptyRule::None)
                .moves(if closed {
                    MoveUnit::None
                } else {
                    MoveUnit::Top
                }),
            GroupRules::new("fan", PileKind::Reserve, fan_slots),
        ],
        vec![
            DealStep::to("row")
                .each(rounds)
                .set_aside(SetAside::new(1).rule(&[], true, 1).rule(&[1], false, 1)),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("fan").fan_rows("row");
    st.redeals = redeals;
    r.stock = Some(st);
    r.aux = Some(AuxRules::new([-1, 0]));
    r
}

#[test]
fn fan_rows_one_pass() {
    check(mini_fan(1, 0, 4, 3, false), 0..40);
}

#[test]
fn fan_rows_redeals() {
    check(mini_fan(2, 2, 3, 3, true), 0..40);
}

/// Two packs and a short fan, so a tall pile overflows onto the last slots.
#[test]
fn fan_rows_overflow() {
    check(mini_fan(2, 0, 2, 3, false), 0..40);
}

/// The opening deal sets cards aside by the rules and returns them to the stock, and a deal
/// opens the pile named by the stock's top card.
#[test]
fn fan_rows_layout() {
    let g = Game::new(mini_fan(1, 0, 4, 1, false)).unwrap();
    let c = |rank: u8, suit: Suit| Card::new(suit, rank);
    let (s_, h_) = (Suit::Spades, Suit::Hearts);
    let deck = [
        c(3, s_),
        c(2, s_),
        c(4, s_),
        c(4, h_),
        c(1, h_),
        c(2, h_),
        c(3, h_),
        c(1, s_),
    ];
    let mut s = g.deal_ordered(&deck).unwrap();
    // stock 0, foundations 1-2, rows 3-6, fan 7-10
    assert_eq!(s.piles[3], [c(3, s_)]);
    assert_eq!(s.piles[4], [c(2, s_)]);
    assert_eq!(s.piles[5], [c(4, h_)]);
    assert_eq!(s.piles[6], [c(1, h_)]);
    let down: Vec<Card> = [c(1, s_), c(4, s_), c(2, h_), c(3, h_)]
        .iter()
        .map(|c| c.down())
        .collect();
    assert_eq!(s.piles[0], down);
    g.play(&mut s, Move::new(Action::Deal)).unwrap();
    assert_eq!(s.piles[7], [c(3, h_)]);
    assert_eq!(s.piles[8], [c(4, h_)]);
    assert!(s.piles[5].is_empty());
    assert_eq!(s.aux[0], 2);
    // The next deal puts the fan back on the open pile (the stock card underneath), then
    // opens the pile of the two.
    g.play(&mut s, Move::new(Action::Deal)).unwrap();
    assert_eq!(s.piles[5], [c(3, h_), c(4, h_)]);
    assert_eq!(s.piles[7], [c(2, h_)]);
    assert_eq!(s.piles[8], [c(2, s_)]);
    assert!(s.piles[4].is_empty());
    assert_eq!(s.aux[0], 1);
}

// ----- A waste that plays aces to a reserve, and recycles its bottom cards ---------------------

/// Two suits, rows empty one card at a time onto a waste that builds up or down in alternating
/// colours (never on the top rank). Aces from the waste go to a reserve, and each such play
/// deals the next stock card. Once, with the stock empty and the reserve not, a deal moves as many
/// of the waste's bottom cards back to the stock as the reserve holds. The win has every row down
/// to one card.
fn mini_bottom_redeal() -> Rules {
    let mut r = Rules::new(
        "mini bottom redeal",
        small(1..=6, &[Suit::Spades, Suit::Hearts], 1),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1)
                .build_rule(Build::new(BuildBy::Alternate, Dir::Either).blocked_ranks(&[6]))
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top)
                .accepts_from(&["tableau"]),
            GroupRules::new("reserve", PileKind::Reserve, 1)
                .build(BuildBy::Any, Dir::Same)
                .empty(EmptyRule::Rank(1))
                .moves(MoveUnit::None)
                .accepts_from(&["waste"]),
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::None, Dir::Any)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top)
                .max_accept(0),
        ],
        vec![
            DealStep::to("tableau").each(3),
            DealStep::to("waste").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste")
        .deal_after_play_to("reserve")
        .redeal_bottom_count_from("reserve");
    st.redeals = 1;
    r.stock = Some(st);
    r.win = WinRule::PilesBuilt {
        group: "tableau".into(),
        length: Some(1),
        build: None,
        empty: Vec::new(),
        non_empty: false,
        pile: None,
        bottom: None,
    };
    r
}

#[test]
fn bottom_redeal() {
    check(mini_bottom_redeal(), 0..60);
}

#[test]
fn bottom_redeal_recycles_waste_bottom() {
    let g = Game::new(mini_bottom_redeal()).unwrap();
    let mut seen = false;
    'seeds: for seed in 0..200u64 {
        let mut stack = vec![(g.deal(seed), 0u32)];
        let mut budget = 200000;
        while let Some((s, depth)) = stack.pop() {
            budget -= 1;
            if budget == 0 || depth > 24 {
                continue;
            }
            for mv in g.legal_moves(&s) {
                let mut n = s.clone();
                g.play(&mut n, mv).unwrap();
                g.validate(&n).unwrap();
                if n.redeals_used == 1 && s.redeals_used == 0 {
                    seen = true;
                    break 'seeds;
                }
                stack.push((n, depth + 1));
            }
        }
    }
    assert!(seen, "no redeal reached");
}

/// Rows built in tiers on their first face-up card and cleared four cards at a time, with a
/// joker in the pack, hands refilled from the stock only once all are empty, and a holding pile.
#[test]
fn tiered_set_rows() {
    let mut r = Rules::new(
        "mini tiered set",
        Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]).with_jokers(1),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("discard", PileKind::Foundation, 1)
                .build(BuildBy::None, Dir::Down)
                .empty(EmptyRule::None)
                .max_accept(0),
            GroupRules::new("hand", PileKind::Cell, 2)
                .moves(MoveUnit::Top)
                .max_accept(0)
                .refill_from(&["stock"]),
            GroupRules::new("hold", PileKind::Cell, 1)
                .build(BuildBy::Any, Dir::Any)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top)
                .max_accept(1)
                .max_cards(1)
                .accepts_from(&["hand"]),
            GroupRules::new("tableau", PileKind::Tableau, 1)
                .build(BuildBy::Any, Dir::Any)
                .empty(EmptyRule::None)
                .moves(MoveUnit::None)
                .max_accept(1)
                .accepts_from(&["hand", "hold"])
                .tiered_set(TieredSet::new("discard", 2, 3)),
        ],
        vec![
            DealStep::to("tableau").each(1).down().ranks(&[4]),
            DealStep::to("tableau").each(1).ranks(&[4]),
            DealStep::to("hand").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.groups[2].refill_if = Some(Cond::Empty(Target::AllIn("hand".into())));
    r.win = WinRule::Empty(vec!["tableau".into()]);
    {
        let g = Game::new(r.clone()).unwrap();
        let s = g.deal(1);
        println!("DBG {}\n{:?}", g.render(&s), g.legal_moves(&s));
    }
    check(r, 0..40);
}

fn mini_waste_match_swaps(columns: u16, rows: u16, ranks: u8, redeals: u32) -> Rules {
    // A grid of single cards, each belonging in the place the pack's order gives it. A card moves
    // only when its twin on the waste matches it, and then it swaps with a card in its row or
    // column; the stock deals on after every swap.
    let n = columns * rows;
    let mut board = GroupRules::new("board", PileKind::Tableau, n)
        .empty(EmptyRule::None)
        .moves(MoveUnit::None)
        .max_cards(1);
    board.layout = Some(Layout::Grid { columns });
    board.accepts_from = Some(Vec::new());
    board.swap_on_waste_match = Some(Adjacency::SameLine);
    let mut r = Rules::new(
        "mini waste-match swaps",
        small(1..=ranks, &Suit::ALL[..(n / ranks as u16) as usize], 2),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1)
                .moves(MoveUnit::None)
                .empty(EmptyRule::None),
            board,
        ],
        vec![
            DealStep::to("board").each(1),
            DealStep::to("waste").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.separate_decks = true;
    let mut st = StockRules::to("waste");
    st.redeals = redeals;
    r.stock = Some(st);
    r.win = WinRule::PackOrder {
        group: "board".into(),
    };
    r
}

#[test]
fn waste_match_swaps_two_by_three_no_redeal() {
    check(mini_waste_match_swaps(3, 2, 3, 0), 0..40);
}

#[test]
fn waste_match_swaps_three_by_three_no_redeal() {
    check(mini_waste_match_swaps(3, 3, 3, 0), 0..40);
}

#[test]
fn waste_match_swaps_three_by_three_one_redeal() {
    check(mini_waste_match_swaps(3, 3, 3, 1), 0..40);
}

#[test]
fn target_card_collapse() {
    // 8-card collapsing line where a deal-time target card (excluding the first 2 piles) must
    // be the sole survivor on pile 0.
    let mut tab = GroupRules::new("tableau", PileKind::Tableau, 8)
        .build(BuildBy::SuitOrRank, Dir::Any)
        .empty(EmptyRule::None)
        .moves(MoveUnit::Top)
        .max_cards(1);
    tab.reach = Some(vec![1, 3]);
    tab.replace_on_drop = Some("foundation".into());
    tab.compact = true;
    let mut r = Rules::new(
        "mini target card",
        small(1..=4, &[Suit::Clubs, Suit::Diamonds], 1),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("foundation", PileKind::Foundation, 1)
                .build(BuildBy::None, Dir::Up)
                .empty(EmptyRule::None)
                .moves(MoveUnit::None),
            tab,
        ],
        vec![
            DealStep::to("tableau").counts(&[1, 1, 1, 0, 0, 0, 0, 0]),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("tableau");
    st.first_empty = true;
    r.stock = Some(st);
    r.win = WinRule::TargetCard {
        group: "tableau".into(),
        discard: "foundation".into(),
        cards: 7,
        exclude_piles: 2,
    };
    check(r, 0..40);
}

#[test]
fn wrap_mid_deal_and_bonus_redeals() {
    // 2-copy 1-suit mini-game with up (4->1->2) and down (3->2->1) paired rows, variable deal
    // counts that wrap mid-deal through the waste, and dynamic bonus redeals from row pairs.
    let mut up = GroupRules::new("up", PileKind::Tableau, 2)
        .build(BuildBy::Suit, Dir::Up)
        .empty(EmptyRule::Rank(4))
        .moves(MoveUnit::Run)
        .min_cards(1)
        .max_cards(3);
    up.build.as_mut().unwrap().wrap = true;
    up.suit = Some(Suit::Clubs);
    let mut down = GroupRules::new("down", PileKind::Tableau, 2)
        .build(BuildBy::Suit, Dir::Down)
        .empty(EmptyRule::Rank(3))
        .moves(MoveUnit::Run)
        .min_cards(1)
        .max_cards(3);
    down.build.as_mut().unwrap().wrap = true;
    down.suit = Some(Suit::Clubs);
    let mut r = Rules::new(
        "mini wrap mid deal",
        small(1..=4, &[Suit::Clubs], 2),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::None)
                .max_accept(0),
            up,
            down,
        ],
        vec![
            DealStep::to("down").ranks(&[3]).each(1),
            DealStep::to("waste").each(2),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste")
        .wrap_mid_deal()
        .bonus_redeals(BonusRedeals::new(&["up", "down"], 4).max_redeals(3));
    st.redeals = 1;
    st.count_per_round = vec![2, 3, 2, 1];
    r.stock = Some(st);
    r.win = WinRule::Empty(vec!["stock".into(), "waste".into()]);
    check(r, 0..40);
}

#[test]
fn staged_empty_foundations() {
    // 2-suit 4-rank mini-game with 4 foundations (2 columns x stride 2) opening sequentially,
    // mirroring suits across columns, and requiring the lowest available rank of the suit with
    // no existing foundation accepting the card.
    let mut found = GroupRules::new("foundation", PileKind::Foundation, 4)
        .build(BuildBy::Suit, Dir::Up)
        .empty(EmptyRule::Any)
        .moves(MoveUnit::None)
        .max_accept(1)
        .max_cards(4)
        .staged_empty(StagedEmpty::new(2, "tableau"));
    found.build.as_mut().unwrap().wrap = true;
    let mut r = Rules::new(
        "mini staged empty",
        small(1..=4, &[Suit::Clubs, Suit::Diamonds], 1),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            found,
            GroupRules::new("tableau", PileKind::Tableau, 2)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top)
                .max_accept(0),
        ],
        vec![
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r.stock = Some(StockRules::to("tableau"));
    r.win = WinRule::AllOnFoundations;
    check(r, 0..40);
}

#[test]
fn even_segments_and_stock_threshold_refill() {
    // 3x3 grid with 12-card pack (ranks 1..=4 numeric, 5..=6 separators).
    // 1 card dealt to center (index 4); 11 cards in open stock.
    // Once stock drops to 4 cards, the 4 reserves auto-refill from stock.
    let mut r = Rules::new(
        "mini even segments",
        small(1..=6, &[Suit::Spades, Suit::Hearts], 1),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::None)
                .max_accept(0),
            GroupRules::new("reserve", PileKind::Reserve, 4)
                .moves(MoveUnit::Top)
                .empty(EmptyRule::None)
                .max_accept(0)
                .max_cards(1)
                .refill_from(&["stock"])
                .refill_if(Cond::StockCards { cmp: Cmp::Le, n: 4 }),
            GroupRules::new("tableau", PileKind::Tableau, 9)
                .moves(MoveUnit::None)
                .empty(EmptyRule::Any)
                .max_cards(1)
                .layout(Layout::Grid { columns: 3 })
                .even_segments(5),
        ],
        vec![
            DealStep::to("tableau").piles(&[4]).each(1),
            DealStep::to("stock").rest(),
        ],
    );
    r.win = WinRule::AllFull {
        group: "tableau".into(),
    };
    check(r, 0..40);
}

#[test]
fn compound_cond_effect_flags_soundness() {
    // 1. Compound Cond (All / Any / Not) referencing a table pile disables unsafe autoplay
    //    and group symmetry. Here autoplaying 1S from tableau[0] would empty tableau[0] and
    //    permanently lock cell[0], turning a winnable deal into a dead end.
    let mut r_guard = Rules::new(
        "compound-cond-autoplay-guard",
        small(1..=3, &[Suit::Spades, Suit::Hearts], 1),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(3),
            GroupRules::new("cell", PileKind::Cell, 1).can_accept_if(Cond::All(vec![
                Cond::Not(Box::new(Cond::Empty(Target::Pile {
                    group: "tableau".into(),
                    pile: 0,
                }))),
                Cond::Any(vec![
                    Cond::NonEmpty(Target::SameIndex("tableau".into())),
                    Cond::CardCount {
                        target: Target::Group("foundation".into()),
                        cmp: Cmp::Ge,
                        n: 2,
                    },
                ]),
            ])),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
        ],
        vec![DealStep::to("tableau").counts(&[1, 2, 3])],
    );
    r_guard.win = WinRule::AllOnFoundations;
    let g = Game::new(r_guard).unwrap();
    let s = g
        .deal_ordered(&[
            Card::new(Suit::Spades, 1),
            Card::new(Suit::Hearts, 1),
            Card::new(Suit::Hearts, 3),
            Card::new(Suit::Hearts, 2),
            Card::new(Suit::Spades, 2),
            Card::new(Suit::Spades, 3),
        ])
        .unwrap();
    assert!(
        safe_steps(&g, &s).is_empty(),
        "compound Cond reading table pile emptiness must disable safe autoplay"
    );
    for strategy in [Strategy::Auto, Strategy::BestFirst, Strategy::DepthFirst] {
        let res = solve(&g, &s, &SolveOptions::default().strategy(strategy));
        match &res.outcome {
            Outcome::Solved(moves) => assert_wins(&g, &s, moves),
            other => panic!("{strategy:?} failed on autoplay-guarded deal: {other:?}"),
        }
    }

    // 2. Differential check: FreeCell-style mini game with compound Cond (All / Any / Not) on
    //    both can_leave_if and can_empty_accept_if.
    let r_fc = Rules::new(
        "mini-compound-cond-freecell",
        small(1..=4, &[Suit::Spades, Suit::Hearts], 1),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(4),
            GroupRules::new("cell", PileKind::Cell, 2).can_leave_if(Cond::All(vec![
                Cond::Not(Box::new(Cond::Empty(Target::AnyIn("tableau".into())))),
                Cond::Any(vec![
                    Cond::NonEmpty(Target::SameIndex("tableau".into())),
                    Cond::CardCount {
                        target: Target::Group("foundation".into()),
                        cmp: Cmp::Ge,
                        n: 2,
                    },
                ]),
            ])),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Run)
                .can_empty_accept_if(Cond::Any(vec![
                    Cond::PileIndex { cmp: Cmp::Eq, n: 0 },
                    Cond::Not(Box::new(Cond::Empty(Target::PrevPile))),
                ])),
        ],
        vec![DealStep::to("tableau").counts(&[3, 3, 2])],
    );
    check(r_fc, 0..40);

    // 3. Differential check: Stock + Waste mini game with compound Cond (All / Any / Not) on
    //    stock.can_deal_if and tableau.can_accept_if (exercises talon compression & autoplay flags).
    let mut r_stock = Rules::new(
        "mini-compound-cond-stock",
        small(1..=4, &[Suit::Spades, Suit::Hearts, Suit::Clubs], 1),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 3)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .max_cards(4),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Run)
                .can_accept_if(Cond::Any(vec![
                    Cond::Empty(Target::Stock),
                    Cond::All(vec![
                        Cond::CardCount {
                            target: Target::SelfPile,
                            cmp: Cmp::Lt,
                            n: 4,
                        },
                        Cond::Not(Box::new(Cond::Full(Target::Pile {
                            group: "foundation".into(),
                            pile: 0,
                        }))),
                    ]),
                ])),
        ],
        vec![
            DealStep::to("tableau").each(2),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st = StockRules::to("waste").can_deal_if(Cond::Any(vec![
        Cond::Empty(Target::AllIn("waste".into())),
        Cond::All(vec![
            Cond::Round { cmp: Cmp::Eq, n: 0 },
            Cond::Not(Box::new(Cond::Empty(Target::AnyIn("tableau".into())))),
        ]),
    ]));
    st.redeals = 1;
    r_stock.stock = Some(st);
    check(r_stock, 0..40);
}

#[test]
fn randomized_cond_hooks_soundness() {
    use dealbreaker::rng::Rng;

    fn pick_cmp(rng: &mut Rng) -> Cmp {
        match rng.below(6) {
            0 => Cmp::Eq,
            1 => Cmp::Ne,
            2 => Cmp::Lt,
            3 => Cmp::Le,
            4 => Cmp::Gt,
            _ => Cmp::Ge,
        }
    }

    fn pick_target(rng: &mut Rng, has_stock: bool) -> Target {
        let n = if has_stock { 10 } else { 8 };
        match rng.below(n) {
            0 => Target::SelfPile,
            1 => Target::PrevPile,
            2 => Target::NextPile,
            3 => Target::Group("tableau".into()),
            4 => Target::AnyIn("tableau".into()),
            5 => Target::AllIn("foundation".into()),
            6 => Target::Pile {
                group: "tableau".into(),
                pile: rng.below(3) as u16,
            },
            7 => Target::Pile {
                group: "foundation".into(),
                pile: 0,
            },
            8 => Target::Stock,
            _ => Target::Waste,
        }
    }

    fn gen_cond(rng: &mut Rng, depth: usize, has_stock: bool, allow_from: bool) -> Cond {
        let kind = if depth == 0 {
            rng.below(7)
        } else {
            rng.below(10)
        };
        match kind {
            0 => Cond::Empty(pick_target(rng, has_stock)),
            1 => Cond::NonEmpty(pick_target(rng, has_stock)),
            2 => Cond::Full(pick_target(rng, has_stock)),
            3 => Cond::CardCount {
                target: pick_target(rng, has_stock),
                cmp: pick_cmp(rng),
                n: rng.below(5) as usize,
            },
            4 => Cond::MaxPileLen {
                group: "tableau".into(),
                cmp: pick_cmp(rng),
                n: rng.below(5) as usize,
            },
            5 => Cond::PileIndex {
                cmp: pick_cmp(rng),
                n: rng.below(3) as usize,
            },
            6 => {
                if allow_from && rng.below(2) == 0 {
                    Cond::From(pick_target(rng, has_stock))
                } else if has_stock {
                    Cond::StockCards {
                        cmp: pick_cmp(rng),
                        n: rng.below(5) as usize,
                    }
                } else {
                    Cond::Round {
                        cmp: pick_cmp(rng),
                        n: rng.below(2) as u32,
                    }
                }
            }
            7 => Cond::Not(Box::new(gen_cond(rng, depth - 1, has_stock, allow_from))),
            8 => Cond::All(vec![
                gen_cond(rng, depth - 1, has_stock, allow_from),
                gen_cond(rng, depth - 1, has_stock, allow_from),
            ]),
            _ => Cond::Any(vec![
                gen_cond(rng, depth - 1, has_stock, allow_from),
                gen_cond(rng, depth - 1, has_stock, allow_from),
            ]),
        }
    }

    let mut rng = Rng::new(0xC0AD_500D);
    let mut tested = 0usize;
    let mut attempt = 0usize;
    while tested < 10 && attempt < 80 {
        let with_stock = tested % 2 == 1;
        attempt += 1;
        let mut tab = GroupRules::new("tableau", PileKind::Tableau, 3)
            .build(BuildBy::Alternate, Dir::Down)
            .empty(EmptyRule::Any)
            .moves(MoveUnit::Run);
        match rng.below(4) {
            0 => tab = tab.can_accept_if(gen_cond(&mut rng, 2, with_stock, true)),
            1 => tab = tab.can_empty_accept_if(gen_cond(&mut rng, 2, with_stock, true)),
            2 => tab = tab.can_leave_if(gen_cond(&mut rng, 2, with_stock, false)),
            _ => {
                tab = tab
                    .can_accept_if(gen_cond(&mut rng, 1, with_stock, true))
                    .can_leave_if(gen_cond(&mut rng, 1, with_stock, false));
            }
        }
        let r = if with_stock {
            let mut r = Rules::new(
                &format!("rand-cond-stock-{tested}"),
                small(1..=3, &[Suit::Spades, Suit::Hearts, Suit::Clubs], 1),
                vec![
                    GroupRules::new("stock", PileKind::Stock, 1),
                    GroupRules::new("waste", PileKind::Waste, 1),
                    GroupRules::new("foundation", PileKind::Foundation, 3)
                        .build(BuildBy::Suit, Dir::Up)
                        .empty(EmptyRule::Rank(1))
                        .max_cards(3),
                    tab,
                ],
                vec![
                    DealStep::to("tableau").each(2),
                    DealStep::to("stock").rest().down(),
                ],
            );
            let mut st = StockRules::to("waste").can_deal_if(gen_cond(&mut rng, 2, true, false));
            st.redeals = 1;
            r.stock = Some(st);
            r
        } else {
            Rules::new(
                &format!("rand-cond-fc-{tested}"),
                small(1..=4, &[Suit::Spades, Suit::Hearts], 1),
                vec![
                    GroupRules::new("cell", PileKind::Cell, 2)
                        .empty(EmptyRule::Any)
                        .max_cards(1)
                        .moves(MoveUnit::Top)
                        .can_accept_if(gen_cond(&mut rng, 1, false, true)),
                    GroupRules::new("foundation", PileKind::Foundation, 2)
                        .build(BuildBy::Suit, Dir::Up)
                        .empty(EmptyRule::Rank(1))
                        .max_cards(4),
                    tab,
                ],
                vec![DealStep::to("tableau").counts(&[3, 3, 2])],
            )
        };
        let g = Game::new(r.clone()).unwrap();
        let has_win = (0..10u64).any(|seed| {
            matches!(
                solve(
                    &g,
                    &g.deal(seed),
                    &SolveOptions::default().max_states(20_000)
                )
                .outcome,
                Outcome::Solved(_)
            )
        });
        if !has_win {
            continue;
        }
        check(r, 0..25);
        tested += 1;
    }
    assert_eq!(tested, 10, "expected 10 winnable randomized Cond variants");
}

#[test]
fn cyclic_blocking_deadlock() {
    // 1) Mini-Klondike (SP x, BP *): any-suit building, EmptyRule::None, worrying back allowed.
    //    3 suits x 4 ranks = 12 cards, 3 tableau piles (counts 1, 2, 3), stock -> waste (unlimited).
    let pack1 = Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]);
    let mut r1 = Rules::new(
        "mini-klondike-sp-none-bp-any",
        pack1,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 3)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .moves(MoveUnit::Top)
                .max_cards(4),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Run),
        ],
        vec![
            DealStep::to("tableau").counts(&[0, 1, 2]).down(),
            DealStep::to("tableau").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st1 = StockRules::to("waste");
    st1.unlimited_redeals = true;
    r1.stock = Some(st1);
    check(r1, 0..60);

    // 2) Sink foundations + AltColor building + EmptyRule::None (exercises dynamic unparkables).
    //    4 suits x 3 ranks = 12 cards, 3 tableau piles.
    let pack2 = Pack::new(
        &[Suit::Spades, Suit::Hearts, Suit::Clubs, Suit::Diamonds],
        &[1, 2, 3],
    );
    let mut r2 = Rules::new(
        "mini-sink-alt-deadlock",
        pack2,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 4)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .moves(MoveUnit::None)
                .max_cards(3),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Run),
        ],
        vec![
            DealStep::to("tableau").counts(&[2, 2, 2]),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st2 = StockRules::to("waste");
    st2.unlimited_redeals = true;
    r2.stock = Some(st2);
    check(r2, 0..60);

    // 3) Down-building sink foundations (starting at rank 4) + Up-building tableau + EmptyRule::None.
    let pack3 = Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3, 4]);
    let mut r3 = Rules::new(
        "mini-down-found-deadlock",
        pack3,
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            GroupRules::new("waste", PileKind::Waste, 1),
            GroupRules::new("foundation", PileKind::Foundation, 3)
                .build(BuildBy::Suit, Dir::Down)
                .empty(EmptyRule::Rank(4))
                .moves(MoveUnit::None)
                .max_cards(4),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Up)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("tableau").counts(&[2, 2, 2]),
            DealStep::to("stock").rest().down(),
        ],
    );
    let mut st3 = StockRules::to("waste");
    st3.unlimited_redeals = true;
    r3.stock = Some(st3);
    check(r3, 0..60);

    // 4) Yukon-like MoveUnit::AnyFaceUp + EmptyRule::None: unparkable cards CAN be carried by
    //    lower cards, so deadlock detector must stay safely disabled.
    let pack4 = Pack::new(&[Suit::Spades, Suit::Hearts, Suit::Clubs], &[1, 2, 3]);
    let r4 = Rules::new(
        "mini-yukon-sp-none",
        pack4,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 3)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .moves(MoveUnit::None)
                .max_cards(3),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .empty(EmptyRule::None)
                .moves(MoveUnit::AnyFaceUp),
        ],
        vec![DealStep::to("tableau").counts(&[3, 3, 3])],
    );
    check(r4, 0..40);
}

#[test]
fn suit_agnostic_and_dead_end_pruners() {
    // 1) Suit-agnostic hashing enabled (BuildBy::Any + MoveUnit::Run + WinRule::Empty).
    let pack1 = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4]);
    let mut r1 = Rules::new(
        "mini-suit-agnostic",
        pack1.clone(),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Any, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .moves(MoveUnit::None)
                .max_cards(4),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Run),
        ],
        vec![DealStep::to("tableau").counts(&[3, 3, 2])],
    );
    r1.win = WinRule::Empty(vec!["tableau".into()]);
    check(r1, 0..40);

    // 2) BuildBy::Any + MoveUnit::SuitRun: suit-sensitive MoveUnit must NOT use rank-only hashing.
    let mut r2 = Rules::new(
        "mini-any-build-suit-run",
        pack1,
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2)
                .build(BuildBy::Any, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .moves(MoveUnit::None)
                .max_cards(4),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Any, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::SuitRun),
        ],
        vec![DealStep::to("tableau").counts(&[3, 3, 2])],
    );
    r2.win = WinRule::Empty(vec!["tableau".into()]);
    check(r2, 0..40);

    // 3) wrap_either_single_found (13 ranks, wrapping ±1 single foundation).
    let pack3 = Pack::new(&[Suit::Spades], &(1..=13).collect::<Vec<u8>>());
    let mut f3 = GroupRules::new("foundation", PileKind::Foundation, 1)
        .build(BuildBy::Any, Dir::Either)
        .empty(EmptyRule::Any)
        .moves(MoveUnit::None);
    f3.build.as_mut().unwrap().wrap = true;
    let r3 = Rules::new(
        "mini-wrap-either-single-found",
        pack3,
        vec![
            f3,
            GroupRules::new("tableau", PileKind::Tableau, 6)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("foundation").each(1),
            DealStep::to("tableau").counts(&[2, 2, 2, 2, 2, 2]),
        ],
    );
    check(r3, 0..40);

    // 4) Theorem 4 forced foundation follow-up + foundation max_cards / accepts_from legality.
    let pack4 = Pack::new(
        &[Suit::Spades, Suit::Hearts, Suit::Clubs, Suit::Diamonds],
        &[1, 2, 3],
    );
    let r4 = Rules::new(
        "mini-theorem4-run-split",
        pack4.clone(),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 4)
                .build(BuildBy::Suit, Dir::Up)
                .empty(EmptyRule::Rank(1))
                .moves(MoveUnit::None)
                .max_cards(3),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Run),
        ],
        vec![DealStep::to("tableau").counts(&[3, 3, 3, 3])],
    );
    check(r4, 0..40);

    // 4b) Same shape, but foundation only accepts from cell (not tableau) so theorem4_followup
    //     must never attempt an illegal tableau->foundation transfer.
    let mut f4b = GroupRules::new("foundation", PileKind::Foundation, 4)
        .build(BuildBy::Suit, Dir::Up)
        .empty(EmptyRule::Rank(1))
        .moves(MoveUnit::None)
        .max_cards(3);
    f4b.accepts_from = Some(vec!["cell".into()]);
    let r4b = Rules::new(
        "mini-theorem4-restricted-found",
        pack4,
        vec![
            f4b,
            GroupRules::new("cell", PileKind::Cell, 2).max_cards(1),
            GroupRules::new("tableau", PileKind::Tableau, 4)
                .build(BuildBy::Alternate, Dir::Down)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Run),
        ],
        vec![DealStep::to("tableau").counts(&[3, 3, 3, 3])],
    );
    check(r4b, 0..40);

    // 5) Non-wrapping ±1 single foundation with blocked Kings and stock-to-foundation (Golf).
    let pack5 = Pack::new(&[Suit::Spades], &(1..=13).collect::<Vec<u8>>());
    let mut f5 = GroupRules::new("foundation", PileKind::Foundation, 1)
        .build(BuildBy::Any, Dir::Either)
        .empty(EmptyRule::Any)
        .moves(MoveUnit::None);
    f5.build.as_mut().unwrap().blocked_ranks = vec![13];
    let mut r5 = Rules::new(
        "mini-golf-blocked-kings",
        pack5.clone(),
        vec![
            GroupRules::new("stock", PileKind::Stock, 1),
            f5,
            GroupRules::new("tableau", PileKind::Tableau, 5)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("tableau").counts(&[2, 2, 2, 2, 1]),
            DealStep::to("foundation").each(1),
            DealStep::to("stock").rest().down(),
        ],
    );
    r5.stock = Some(StockRules::to("foundation"));
    r5.win = WinRule::Empty(vec!["tableau".into()]);
    check(r5, 0..40);

    // 6) Non-empty sink foundation with `empty_suit` still uses suit-agnostic hashing (Black Hole).
    let pack6 = Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 4, 5, 6]);
    let mut f6 = GroupRules::new("foundation", PileKind::Foundation, 1)
        .build(BuildBy::Any, Dir::Either)
        .empty(EmptyRule::Any)
        .moves(MoveUnit::None);
    f6.empty_suit = Some(Suit::Spades);
    f6.build.as_mut().unwrap().wrap = true;
    let r6 = Rules::new(
        "mini-black-hole-empty-suit-sink",
        pack6,
        vec![
            f6,
            GroupRules::new("tableau", PileKind::Tableau, 5)
                .empty(EmptyRule::None)
                .moves(MoveUnit::Top),
        ],
        vec![
            DealStep::to("foundation").ranks(&[1]).each(1),
            DealStep::to("tableau").counts(&[3, 2, 2, 2, 2]),
        ],
    );
    check(r6, 0..40);
}
