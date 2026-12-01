use super::*;
use crate::presets;

#[test]
fn compile_rejects_invalid_rules() {
    let mut r = presets::freecell();
    r.pack.copies = 0;
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/pack/copies");
    assert_eq!(e.kind, RulesErrorKind::InvalidCount);
    assert!(e.message.contains("empty"));

    let mut r = presets::freecell();
    r.pack.ranks = vec![0];
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/pack/ranks/0");
    assert_eq!(e.kind, RulesErrorKind::InvalidValue);
    assert!(e.message.contains("1..=13"));

    let mut r = presets::freecell();
    r.pack.ranks = vec![1, 1];
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/pack/ranks/1");
    assert_eq!(e.kind, RulesErrorKind::InvalidValue);
    assert!(e.message.contains("twice"));

    let mut r = presets::freecell();
    r.groups[0].name = r.groups[1].name.clone();
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/1/name");
    assert_eq!(e.kind, RulesErrorKind::DuplicateGroup);
    assert!(e.message.contains("two groups"));

    let mut r = presets::freecell();
    r.groups[0].count = 0;
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/0/count");
    assert_eq!(e.kind, RulesErrorKind::InvalidCount);
    assert!(e.message.contains("no piles"));

    let mut r = presets::klondike1();
    r.groups[0].count = 2;
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/0/count");
    assert_eq!(e.kind, RulesErrorKind::InvalidCount);
    assert!(e.message.contains("exactly one pile"));

    let mut r = presets::freecell();
    r.groups[2].complete_runs = true;
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/complete_runs");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("complete_runs"));

    let mut r = presets::freecell();
    r.groups[0].piles.push(PileOverride::on(&[99]));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/0/piles/0/piles/0");
    assert_eq!(e.kind, RulesErrorKind::InvalidValue);
    assert!(e.message.contains("doesn't exist"));

    let mut r = presets::freecell();
    r.groups[2].layout = Some(Layout::Covers {
        covered_by: vec![vec![]],
    });
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/layout/covers/covered_by");
    assert_eq!(e.kind, RulesErrorKind::InvalidCount);
    assert!(e.message.contains("covered_by"));

    let mut r = presets::freecell();
    let count = r.groups[2].count as usize;
    let mut bad = vec![vec![]; count];
    bad[0] = vec![99];
    r.groups[2].layout = Some(Layout::Covers { covered_by: bad });
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/layout/covers/covered_by");
    assert_eq!(e.kind, RulesErrorKind::InvalidValue);
    assert!(e.message.contains("doesn't exist"));
}

#[test]
fn compile_rejects_invalid_stock_redeal_removal_win_and_score_rules() {
    // Build step out of range.
    let mut r = presets::freecell();
    r.groups[2].build.as_mut().unwrap().step = 0;
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/build/step");
    assert_eq!(e.kind, RulesErrorKind::InvalidValue);
    assert!(e.message.contains("build step"));

    // after_pile with mismatched group pile count.
    let mut r = presets::freecell();
    r.groups[2].empty = Some(EmptyRule::AfterPile {
        group: "cell".into(),
        offset: 1,
    });
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/empty/after_pile/group");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("same pile count"));

    // refill_count == 0.
    let mut r = presets::freecell();
    r.groups[2].refill_count = Some(0);
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/refill_count");
    assert_eq!(e.kind, RulesErrorKind::InvalidCount);
    assert!(e.message.contains("refill_count"));

    // final_from_same_index with mismatched pile count.
    let mut r = presets::freecell();
    r.groups[2].final_from_same_index = Some("cell".into());
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/final_from_same_index");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("same pile count"));

    // can_leave_if with slice non-multiple.
    let mut r = presets::freecell();
    r.groups[2].can_leave_if = Some(Cond::Empty(Target::Slice("cell".into())));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/can_leave_if/empty/slice");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("nonzero multiple"));

    // Stock rules + tableau redeal together.
    let mut r = presets::klondike1();
    r.redeal = Some(RedealRules::new("tableau", RedealHow::RotateBottom));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/redeal");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("both stock rules and a tableau redeal"));

    // GridShuffle redeal without grid layout.
    let mut r = presets::la_belle_lucie();
    r.redeal.as_mut().unwrap().how = RedealHow::GridShuffle;
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/redeal/how");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("grid layout"));

    // Redeal per_pile == 0.
    let mut r = presets::la_belle_lucie();
    r.redeal.as_mut().unwrap().how = RedealHow::Shuffle { per_pile: 0 };
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/redeal/how/shuffle/per_pile");
    assert_eq!(e.kind, RulesErrorKind::InvalidCount);
    assert!(e.message.contains("per_pile"));

    // Grid layout with 0 columns or non-dividing pile count.
    let mut r = presets::freecell();
    r.groups[2].layout = Some(Layout::Grid { columns: 0 });
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/layout");
    assert_eq!(e.kind, RulesErrorKind::InvalidCount);
    assert!(e.message.contains("whole rows"));
    let mut r = presets::freecell();
    r.groups[2].layout = Some(Layout::Grid { columns: 3 });
    assert!(Game::new(r).unwrap_err().message.contains("whole rows"));

    // Pyramid / TriPeaks pile count mismatches.
    let mut r = presets::freecell();
    r.groups[2].layout = Some(Layout::Pyramid { rows: 3 });
    assert!(Game::new(r).unwrap_err().message.contains("pyramid"));
    let mut r = presets::freecell();
    r.groups[2].layout = Some(Layout::TriPeaks);
    assert!(Game::new(r).unwrap_err().message.contains("28 piles"));

    // Stock validation errors.
    let mut r = presets::klondike1();
    r.stock.as_mut().unwrap().to = "stock".into();
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/stock/to");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("deal to itself"));

    let mut r = presets::klondike1();
    r.stock.as_mut().unwrap().count = 0;
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/stock/count");
    assert_eq!(e.kind, RulesErrorKind::InvalidCount);
    assert!(e.message.contains("stock count"));

    let mut r = presets::klondike1();
    r.stock.as_mut().unwrap().count_per_round = vec![1, 0];
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/stock/count_per_round/1");
    assert_eq!(e.kind, RulesErrorKind::InvalidCount);
    assert!(e.message.contains("count_per_round"));

    let mut r = presets::klondike1();
    r.stock.as_mut().unwrap().final_to = Some("stock".into());
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/stock/final_to");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("final_to"));

    let mut r = presets::klondike1();
    r.stock.as_mut().unwrap().skip_empty = true;
    r.stock.as_mut().unwrap().first_empty = true;
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/stock/skip_empty");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("skip_empty"));

    let mut r = presets::freecell();
    r.stock = Some(StockRules::to("tableau"));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/stock");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("no stock group"));

    let mut r = presets::klondike1();
    r.stock.as_mut().unwrap().to = "foundation".into();
    r.stock.as_mut().unwrap().redeals = 1;
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/stock/redeals");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("gather from a foundation"));

    // Removal validation errors.
    let mut r = presets::pyramid();
    r.removal[0].kind = RemovalKind::BetweenMatch { max_len: 0 };
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/removal/0/kind/between_match/max_len");
    assert_eq!(e.kind, RulesErrorKind::InvalidCount);
    assert!(e.message.contains("between_match"));

    let mut r = presets::pyramid();
    r.removal[0].kind = RemovalKind::ContiguousSumMultiple {
        divisor: 0,
        max_len: 2,
    };
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/removal/0/kind/contiguous_sum_multiple/divisor");
    assert_eq!(e.kind, RulesErrorKind::InvalidCount);
    assert!(e.message.contains("divisor"));

    let mut r = presets::pyramid();
    r.removal[0].kind = RemovalKind::ContiguousSumMultiple {
        divisor: 10,
        max_len: 0,
    };
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/removal/0/kind/contiguous_sum_multiple/max_len");
    assert_eq!(e.kind, RulesErrorKind::InvalidCount);
    assert!(e.message.contains("max_len"));

    let mut r = presets::pyramid();
    r.removal[0].kind = RemovalKind::ContiguousSumMultiple {
        divisor: 10,
        max_len: 3,
    };
    r.removal[0].min_len = Some(4);
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/removal/0/min_len");
    assert_eq!(e.kind, RulesErrorKind::InvalidCount);
    assert!(e.message.contains("min_len"));

    let mut r = presets::klondike1();
    r.stock.as_mut().unwrap().open_next_on_rank = Some(14);
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/stock/open_next_on_rank");
    assert_eq!(e.kind, RulesErrorKind::InvalidValue);
    assert!(e.message.contains("open_next_on_rank"));

    let mut r = presets::freecell();
    r.groups[2].can_empty_accept_if = Some(Cond::NonEmpty(Target::SameIndex("nonexistent".into())));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/can_empty_accept_if/non_empty/same_index");
    assert_eq!(e.kind, RulesErrorKind::UnknownGroup);
    assert!(e.message.contains("no group named"));

    let mut r = presets::freecell();
    r.groups[2].empty_match_suit_of = Some("nonexistent".into());
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/empty_match_suit_of");
    assert_eq!(e.kind, RulesErrorKind::UnknownGroup);
    assert!(e.message.contains("no group named"));

    // Batch R3 validation & soundness checks.
    let mut r = presets::freecell();
    r.groups[2].empty = Some(EmptyRule::AfterPileBottom {
        group: "nonexistent".into(),
        pile: 0,
        offset: 1,
    });
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/empty/after_pile_bottom/group");
    assert_eq!(e.kind, RulesErrorKind::UnknownGroup);
    assert!(e.message.contains("no group named"));

    let mut r = presets::freecell();
    r.groups[2].empty = Some(EmptyRule::AfterPileBottom {
        group: "cell".into(),
        pile: 99,
        offset: 1,
    });
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/empty/after_pile_bottom/pile");
    assert_eq!(e.kind, RulesErrorKind::InvalidValue);
    assert!(e.message.contains("doesn't exist"));

    let mut r = presets::freecell();
    r.groups[2]
        .piles
        .push(PileOverride::on(&[0]).empty(EmptyRule::AfterPileBottom {
            group: "cell".into(),
            pile: 99,
            offset: 1,
        }));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/piles/0/empty/after_pile_bottom/pile");
    assert_eq!(e.kind, RulesErrorKind::InvalidValue);
    assert!(e.message.contains("doesn't exist"));

    let mut r = presets::freecell();
    r.groups[2].empty = Some(EmptyRule::ExceptRanks(vec![14]));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/empty/except_ranks/0");
    assert_eq!(e.kind, RulesErrorKind::InvalidValue);
    assert!(e.message.contains("1..=13"));

    let mut r = presets::freecell();
    r.groups[2].can_accept_if = Some(Cond::NonEmpty(Target::SameIndex("nonexistent".into())));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/can_accept_if/non_empty/same_index");
    assert_eq!(e.kind, RulesErrorKind::UnknownGroup);
    assert!(e.message.contains("no group named"));

    let mut r = presets::freecell();
    r.groups[2].can_accept_if = Some(Cond::Full(Target::Pile {
        group: "cell".into(),
        pile: 99,
    }));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/can_accept_if/full/pile/pile");
    assert_eq!(e.kind, RulesErrorKind::InvalidValue);

    let mut r = presets::freecell();
    r.groups[2].can_accept_if = Some(Cond::Aux {
        slot: 2,
        cmp: Cmp::Eq,
        n: 0,
    });
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/can_accept_if/aux/slot");
    assert_eq!(e.kind, RulesErrorKind::InvalidValue);

    let mut r = presets::freecell();
    r.groups[2].from_pile_sets = Some(FromPileSets::new("nonexistent", vec![vec![0]]));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/from_pile_sets/group");
    assert_eq!(e.kind, RulesErrorKind::UnknownGroup);
    assert!(e.message.contains("no group named"));

    let mut r = presets::freecell();
    r.groups[2].from_pile_sets = Some(FromPileSets::new("cell", vec![vec![99]]));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/from_pile_sets/to/0/0");
    assert_eq!(e.kind, RulesErrorKind::InvalidValue);
    assert!(e.message.contains("doesn't exist"));

    let mut r = presets::freecell();
    r.groups[2].flush_at_len = Some(FlushAtLen::new(0, "foundation"));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/flush_at_len/len");
    assert_eq!(e.kind, RulesErrorKind::InvalidCount);
    assert!(e.message.contains("len must be at least 1"));

    let mut r = presets::freecell();
    r.groups[2].flush_at_len = Some(FlushAtLen::new(4, "nonexistent"));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/flush_at_len/to");
    assert_eq!(e.kind, RulesErrorKind::UnknownGroup);
    assert!(e.message.contains("no group named"));

    let mut r = presets::freecell();
    r.groups[2].flush_at_len = Some(FlushAtLen::new(4, "foundation").pull_from("nonexistent"));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/flush_at_len/pull_from");
    assert_eq!(e.kind, RulesErrorKind::UnknownGroup);
    assert!(e.message.contains("no group named"));

    let mut r = presets::klondike1();
    r.stock.as_mut().unwrap().redeal_redistribute_reverse = true;
    r.stock.as_mut().unwrap().unlimited_redeals = true;
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/stock/redeal_redistribute_reverse");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("redeal_redistribute_reverse"));

    let mut r = presets::klondike1();
    r.stock.as_mut().unwrap().skip_when_same_index_full = Some("nonexistent".into());
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/stock/skip_when_same_index_full");
    assert_eq!(e.kind, RulesErrorKind::UnknownGroup);
    assert!(e.message.contains("no group named"));

    let mut r = presets::freecell();
    r.groups[0].from_pile_map = Some(FromPileMap::new("tableau", &[0]).except_ranks(&[99]));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/0/from_pile_map/except_ranks/0");
    assert_eq!(e.kind, RulesErrorKind::InvalidValue);
    assert!(e.message.contains("1..=13"));

    let mut r = presets::pyramid();
    r.removal[0].adjacent = Some(Adjacency::Eight);
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/removal/0/from");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("exactly one grid group"));

    let mut r = presets::pyramid();
    r.removal[0].from = vec!["tableau".into()];
    r.removal[0].adjacent = Some(Adjacency::Eight);
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/removal/0/adjacent");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("grid layout"));

    // WinRule validation errors.
    let mut r = presets::poker_squares();
    r.win = WinRule::AllOnFoundations;
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/win");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("no foundations"));

    let mut r = presets::freecell();
    r.win = WinRule::Score { at_least: 10 };
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/win");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("score rule"));

    let mut r = presets::montana();
    r.win = WinRule::Rows {
        group: "tableau".into(),
        length: Some(99),
    };
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/win/rows/length");
    assert_eq!(e.kind, RulesErrorKind::InvalidCount);
    assert!(e.message.contains("longer than a row"));

    // ScoreRules validation errors.
    let mut r = presets::poker_squares();
    r.groups[2].layout = None;
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/score/group");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("grid layout"));

    let mut r = presets::cribbage_squares();
    if let Some(ScoreRules {
        hands: Hands::Cribbage(ref mut cr),
        ..
    }) = r.score
    {
        cr.starter = Some("tableau".into());
    }
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/score/hands/cribbage/starter");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("starter"));

    // Batch R2 validation errors: CompactColumns/fission_shift/fill_grid_holes_then_row/AllIsolated/push_off_to cycle.
    let mut r = presets::la_belle_lucie();
    r.redeal.as_mut().unwrap().how = RedealHow::CompactColumns { refill_from: None };
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/redeal/how");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("grid layout"));

    let mut r = presets::freecell();
    r.groups[2].fission_shift = true;
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/fission_shift");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("grid layout"));

    let mut r = presets::freecell();
    r.win = WinRule::AllIsolated {
        group: "tableau".into(),
        empty: vec![],
    };
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/win/all_isolated/group");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("grid layout"));

    let mut r = presets::klondike1();
    r.stock.as_mut().unwrap().fill_grid_holes_then_row = true;
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/stock/fill_grid_holes_then_row");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("grid target"));

    let mut r = presets::freecell();
    r.groups[2].push_off_to = vec!["tableau".into()];
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/push_off_to");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
    assert!(e.message.contains("cycle"));

    let mut r = presets::freecell();
    r.groups[2].layout = Some(Layout::GridVertical { columns: 3 });
    assert!(Game::new(r).unwrap_err().message.contains("whole rows"));

    let mut r = presets::freecell();
    r.groups[2].layout = Some(Layout::GridBottomOpen { columns: 3 });
    assert!(Game::new(r).unwrap_err().message.contains("whole rows"));
}

#[test]
fn structured_errors_cover_all_kinds_and_json_pointers() {
    // UnknownGroup in refill_from, deal, win, and aux.
    let mut r = presets::freecell();
    r.groups[2].refill_from = vec!["missing".into()];
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/refill_from/0");
    assert_eq!(e.kind, RulesErrorKind::UnknownGroup);

    let mut r = presets::freecell();
    r.deal.push(DealStep::to("missing").each(1));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/deal/1/to");
    assert_eq!(e.kind, RulesErrorKind::UnknownGroup);

    let mut r = presets::freecell();
    r.win = WinRule::Empty(vec!["tableau".into(), "missing".into()]);
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/win/empty/1");
    assert_eq!(e.kind, RulesErrorKind::UnknownGroup);

    let mut r = presets::freecell();
    r.aux = Some(AuxRules::new([0, 0]).gate(
        AuxEvent::Deal,
        AuxCond::AnyEmpty {
            group: "missing".into(),
        },
    ));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/aux/gates/0/require/any_empty/group");
    assert_eq!(e.kind, RulesErrorKind::UnknownGroup);

    // CapacityExceeded: too many groups, too many piles, pack too large.
    let mut r = presets::freecell();
    for i in 0..65 {
        r.groups
            .push(GroupRules::new(&format!("g{i}"), PileKind::Cell, 1));
    }
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups");
    assert_eq!(e.kind, RulesErrorKind::CapacityExceeded);

    let mut r = presets::freecell();
    r.groups[2].count = 2000;
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/groups/2/count");
    assert_eq!(e.kind, RulesErrorKind::CapacityExceeded);

    let mut r = presets::freecell();
    r.pack.copies = 100;
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/pack");
    assert_eq!(e.kind, RulesErrorKind::CapacityExceeded);

    // Deal count/value errors.
    let mut r = presets::klondike1();
    r.deal.pop();
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/deal");
    assert_eq!(e.kind, RulesErrorKind::InvalidCount);

    let mut r = presets::freecell();
    r.deal[0].piles = Some(vec![99]);
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/deal/0/piles/0");
    assert_eq!(e.kind, RulesErrorKind::InvalidValue);

    // Aux invalid slot and incompatible op.
    let mut r = presets::freecell();
    r.aux = Some(AuxRules::new([0, 0]).update(AuxEvent::Deal, None, 2, AuxOp::Set(1)));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/aux/updates/0/slot");
    assert_eq!(e.kind, RulesErrorKind::InvalidValue);

    let mut r = presets::freecell();
    r.aux = Some(AuxRules::new([0, 0]).update(AuxEvent::Deal, None, 0, AuxOp::SourcePile));
    let e = Game::new(r).unwrap_err();
    assert_eq!(e.path, "/aux/updates/0/op");
    assert_eq!(e.kind, RulesErrorKind::IncompatibleRules);
}

#[test]
fn min_cards_override_splits_symmetry_classes() {
    let mut ov = PileOverride::on(&[0]);
    ov.min_cards = Some(1);
    let r = Rules::new(
        "min_cards_sym",
        Pack::new(
            &[crate::card::Suit::Spades, crate::card::Suit::Hearts],
            &[1, 2, 3],
        ),
        vec![
            GroupRules::new("foundation", PileKind::Foundation, 2),
            GroupRules::new("tableau", PileKind::Tableau, 3)
                .build(BuildBy::Alternate, Dir::Down)
                .moves(MoveUnit::Top)
                .pile(ov),
        ],
        vec![DealStep::to("tableau").rest()],
    );
    let g = Game::new(r).unwrap();
    let tab = g.groups.iter().find(|gr| gr.name == "tableau").unwrap();
    assert!(!tab.symmetric);
    assert_eq!(tab.sym_classes.len(), 2);
    // Pile 0 (min_cards=1) must not share a symmetry class with piles 1 and 2 (min_cards=0).
    let p0 = tab.start;
    assert_eq!(g.pile_sym_class[p0 as usize], u16::MAX);
    assert_ne!(g.pile_sym_class[(p0 + 1) as usize], u16::MAX);
    assert_eq!(
        g.pile_sym_class[(p0 + 1) as usize],
        g.pile_sym_class[(p0 + 2) as usize]
    );
}

#[test]
fn batch_r3_soundness_flags_disabled() {
    // AfterPileBottom disables symmetry on both groups, autoplay, and sink on target pile.
    let mut r = presets::freecell();
    r.groups[2].empty = Some(EmptyRule::AfterPileBottom {
        group: "foundation".into(),
        pile: 0,
        offset: 1,
    });
    let g = Game::new(r).unwrap();
    let fnd = g.groups.iter().find(|gr| gr.name == "foundation").unwrap();
    let tab = g.groups.iter().find(|gr| gr.name == "tableau").unwrap();
    assert!(!g.any_autoplay);
    assert!(!fnd.symmetric);
    assert!(!tab.symmetric);
    assert!(!g.pile_rules[fnd.start as usize].sink);

    // redeal_redistribute_reverse disables compress_talon, autoplay, and symmetry.
    let mut r = presets::klondike1();
    r.groups[3].count = 4;
    r.deal = vec![
        DealStep::to("tableau").each(2),
        DealStep::to("stock").rest().down(),
    ];
    let mut st = StockRules::to("tableau").redeal_redistribute_reverse();
    st.redeals = 4;
    r.stock = Some(st);
    let g = Game::new(r).unwrap();
    assert!(!g.compress_talon);
    assert!(!g.any_autoplay);
    let tab = g.groups.iter().find(|gr| gr.name == "tableau").unwrap();
    assert!(!tab.symmetric);
    assert!(!tab.symmetric_when_no_stock);

    // skip_when_same_index_full disables compress_talon, autoplay, and symmetry on both.
    let mut r = presets::klondike1();
    r.groups[3].count = 4;
    r.groups
        .push(GroupRules::new("res", PileKind::Reserve, 4).max_cards(1));
    r.deal = vec![
        DealStep::to("tableau").each(1),
        DealStep::to("stock").rest().down(),
    ];
    r.stock = Some(StockRules::to("tableau").skip_when_same_index_full("res"));
    let g = Game::new(r).unwrap();
    assert!(!g.compress_talon);
    assert!(!g.any_autoplay);
    assert!(
        !g.groups
            .iter()
            .find(|gr| gr.name == "tableau")
            .unwrap()
            .symmetric
    );
    assert!(
        !g.groups
            .iter()
            .find(|gr| gr.name == "res")
            .unwrap()
            .symmetric
    );

    // can_accept_if NonEmpty(SameIndex) disables symmetry on all involved groups and autoplay.
    let mut r = presets::freecell();
    r.groups[2].can_accept_if = Some(Cond::NonEmpty(Target::SameIndex("cell".into())));
    let g = Game::new(r).unwrap();
    let cell = g.groups.iter().find(|gr| gr.name == "cell").unwrap();
    let tab = g.groups.iter().find(|gr| gr.name == "tableau").unwrap();
    assert!(!g.any_autoplay);
    assert!(g.effects.contains(EffectFlags::DISABLES_SAFE_AUTOPLAY));
    assert!(g.effects.contains(EffectFlags::BREAKS_GROUP_SYMMETRY));
    assert!(g.effects.contains(EffectFlags::READS_EMPTY_PILES));
    assert!(!cell.symmetric);
    assert!(!tab.symmetric);

    // from_pile_sets disables symmetry on both groups.
    let mut r = presets::freecell();
    r.groups[1].from_pile_sets = Some(FromPileSets::new("tableau", vec![vec![0]]));
    let g = Game::new(r).unwrap();
    let fnd = g.groups.iter().find(|gr| gr.name == "foundation").unwrap();
    let tab = g.groups.iter().find(|gr| gr.name == "tableau").unwrap();
    assert!(!fnd.symmetric);
    assert!(!tab.symmetric);

    // flush_at_len and match_depth_suit disable autoplay and sink.
    let mut r = presets::freecell();
    r.groups[2].flush_at_len = Some(FlushAtLen::new(4, "foundation"));
    let g = Game::new(r).unwrap();
    assert!(!g.any_autoplay);

    let mut r = presets::freecell();
    r.groups[2].match_depth_suit = true;
    let g = Game::new(r).unwrap();
    assert!(!g.any_autoplay);
}

#[test]
fn effect_flags_derived_from_v2_cond_hooks() {
    // Waste-only Empty(Waste) in stock.can_deal_if preserves autoplay & talon compression.
    let mut r = presets::klondike1();
    r.stock.as_mut().unwrap().can_deal_if = Some(Cond::Empty(Target::AllIn("waste".into())));
    let g = Game::new(r).unwrap();
    assert!(g.effects.contains(EffectFlags::READS_EMPTY_PILES));
    assert!(!g.effects.contains(EffectFlags::DISABLES_SAFE_AUTOPLAY));
    assert!(!g.effects.contains(EffectFlags::DISABLES_TALON_COMPRESS));
    assert!(g.any_autoplay);
    assert!(g.compress_talon);

    // Non-waste NonEmpty in stock.can_deal_if disables safe autoplay.
    let mut r = presets::klondike1();
    r.stock.as_mut().unwrap().can_deal_if = Some(Cond::NonEmpty(Target::AllIn("tableau".into())));
    let g = Game::new(r).unwrap();
    assert!(g.effects.contains(EffectFlags::DISABLES_SAFE_AUTOPLAY));
    assert!(!g.any_autoplay);

    // Empty(Stock) in can_leave_if disables talon compression without breaking autoplay/symmetry.
    let mut r = presets::klondike1();
    r.groups[3].can_leave_if = Some(Cond::Empty(Target::Stock));
    let g = Game::new(r).unwrap();
    assert!(g.effects.contains(EffectFlags::DISABLES_TALON_COMPRESS));
    assert!(!g.effects.contains(EffectFlags::DISABLES_SAFE_AUTOPLAY));
    assert!(!g.compress_talon);
    assert!(g.any_autoplay);
    assert!(g.groups[3].symmetric);

    // Round in can_accept_if disables safe autoplay and talon compression.
    let mut r = presets::klondike1();
    r.groups[2].can_accept_if = Some(Cond::Round { cmp: Cmp::Eq, n: 0 });
    let g = Game::new(r).unwrap();
    assert!(g.effects.contains(EffectFlags::DISABLES_SAFE_AUTOPLAY));
    assert!(g.effects.contains(EffectFlags::DISABLES_TALON_COMPRESS));
    assert!(!g.compress_talon);
    assert!(!g.any_autoplay);

    // StockCards in refill_if disables safe autoplay and talon compression.
    let mut r = presets::klondike1();
    r.groups[3].refill_if = Some(Cond::StockCards { cmp: Cmp::Le, n: 4 });
    let g = Game::new(r).unwrap();
    assert!(g.effects.contains(EffectFlags::DISABLES_SAFE_AUTOPLAY));
    assert!(g.effects.contains(EffectFlags::DISABLES_TALON_COMPRESS));
    assert!(g.effects.contains(EffectFlags::READS_PILE_INTERIOR));

    // compact_if Empty(Stock) disables talon compression without disabling autoplay.
    let mut r = presets::klondike1();
    r.groups[3].compact = true;
    r.groups[3].compact_if = Some(Cond::Empty(Target::Stock));
    let g = Game::new(r).unwrap();
    assert!(g.effects.contains(EffectFlags::DISABLES_TALON_COMPRESS));
    assert!(!g.effects.contains(EffectFlags::DISABLES_SAFE_AUTOPLAY));
    assert!(!g.compress_talon);
    assert!(g.any_autoplay);

    // flip_if Empty(AnyIn) disables safe autoplay.
    let mut r = presets::klondike1();
    r.groups[3].flip_if = Some(Cond::Empty(Target::AnyIn("tableau".into())));
    let g = Game::new(r).unwrap();
    assert!(g.effects.contains(EffectFlags::DISABLES_SAFE_AUTOPLAY));
    assert!(!g.any_autoplay);
}
