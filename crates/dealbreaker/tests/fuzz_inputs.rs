//! Property and mutation-based fuzz tests for untrusted inputs:
//! `Card::from_str`, `Rules::from_json` + `Game::new` + `deal`/`legal_steps`/`solve`,
//! `state_from_json` / `hint_state_from_json`, and `Step` deserialization / `play_step`.
//!
//! Runs deterministically with zero extra dependencies so CI exercises every parser and
//! compiler boundary on every push.

use dealbreaker::game::{Board, CompiledCond};
use dealbreaker::protocol::{format_step_json, parse_cards_json, parse_opts_json, parse_strategy};
use dealbreaker::rng::Rng;
use dealbreaker::rules::migrate::migrate_v1_json;
use dealbreaker::solver::{BenchHasher, BoardArena};
use dealbreaker::*;
use serde_json::{json, Value};

const EDGE_VALUES: &[&str] = &[
    "null",
    "true",
    "false",
    "0",
    "1",
    "2",
    "255",
    "65535",
    "-1",
    "\"\"",
    "\"nonexistent\"",
    "\"stock\"",
    "\"tableau\"",
    "\"foundation\"",
    "[]",
    "[0]",
    "[999]",
    "[0, 0]",
    "{}",
];

fn random_ascii(rng: &mut Rng, max_len: usize) -> String {
    let len = rng.below((max_len + 1) as u64) as usize;
    let mut s = String::with_capacity(len);
    for _ in 0..len {
        let b = (0x20 + rng.below(95) as u8) as char;
        s.push(b);
    }
    s
}

fn mutate_json_string(rng: &mut Rng, base: &str) -> String {
    let mut bytes = base.as_bytes().to_vec();
    if bytes.is_empty() {
        return random_ascii(rng, 16);
    }
    let ops = 1 + rng.below(4);
    for _ in 0..ops {
        match rng.below(4) {
            0 => {
                // Truncate.
                let at = rng.below(bytes.len() as u64) as usize;
                bytes.truncate(at);
                if bytes.is_empty() {
                    break;
                }
            }
            1 => {
                // Flip a byte to printable ASCII.
                let idx = rng.below(bytes.len() as u64) as usize;
                bytes[idx] = 0x20 + rng.below(95) as u8;
            }
            2 => {
                // Delete a slice.
                let start = rng.below(bytes.len() as u64) as usize;
                let len = (1 + rng.below(8) as usize).min(bytes.len() - start);
                bytes.drain(start..start + len);
                if bytes.is_empty() {
                    break;
                }
            }
            _ => {
                // Insert a random JSON punctuation or digit.
                const CHARS: &[u8] = b"{}[]\":,019-truefalsn?";
                let idx = rng.below((bytes.len() + 1) as u64) as usize;
                let ch = CHARS[rng.below(CHARS.len() as u64) as usize];
                bytes.insert(idx, ch);
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn mutate_value(rng: &mut Rng, val: &mut Value) {
    match val {
        Value::Object(map) => {
            if map.is_empty() {
                return;
            }
            let keys: Vec<String> = map.keys().cloned().collect();
            let k = &keys[rng.below(keys.len() as u64) as usize];
            if rng.below(3) == 0 {
                let replacement: Value =
                    serde_json::from_str(EDGE_VALUES[rng.below(EDGE_VALUES.len() as u64) as usize])
                        .unwrap();
                map.insert(k.clone(), replacement);
            } else if rng.below(4) == 0 {
                map.remove(k);
            } else if let Some(child) = map.get_mut(k) {
                mutate_value(rng, child);
            }
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                let v: Value =
                    serde_json::from_str(EDGE_VALUES[rng.below(EDGE_VALUES.len() as u64) as usize])
                        .unwrap();
                arr.push(v);
            } else {
                match rng.below(3) {
                    0 => {
                        let i = rng.below(arr.len() as u64) as usize;
                        mutate_value(rng, &mut arr[i]);
                    }
                    1 => {
                        let i = rng.below(arr.len() as u64) as usize;
                        arr.remove(i);
                    }
                    _ => {
                        let v = arr[rng.below(arr.len() as u64) as usize].clone();
                        arr.push(v);
                    }
                }
            }
        }
        _ => {
            *val = serde_json::from_str(EDGE_VALUES[rng.below(EDGE_VALUES.len() as u64) as usize])
                .unwrap();
        }
    }
}

#[test]
fn card_from_str_never_panics() {
    // Exhaustive 1-byte and selected 2-byte ASCII inputs.
    for b in 0u8..=127 {
        let buf = [b];
        let s = std::str::from_utf8(&buf).unwrap();
        let _ = s.parse::<Card>();
    }
    let prefixes = ["", "~", "1", "10", "J", "A", "K", "Q", "?"];
    let suffixes = ["", "S", "H", "D", "C", "K", "s", "?", "0", "9", "Z", "~"];
    for p in prefixes {
        for s in suffixes {
            let candidate = format!("{p}{s}");
            if let Ok(c) = candidate.parse::<Card>() {
                // Any successfully parsed card must round-trip cleanly.
                assert_eq!(c.to_string().parse::<Card>().unwrap(), c);
            }
        }
    }

    // Random ASCII & multi-byte UTF-8 strings.
    let mut rng = Rng::new(0xC0DE_CAFE);
    for _ in 0..5_000 {
        let s = random_ascii(&mut rng, 12);
        if let Ok(c) = s.parse::<Card>() {
            assert_eq!(c.to_string().parse::<Card>().unwrap(), c);
        }
    }
    for utf8 in ["♠", "A♠", "~♠", "🃏", "10♥", "é", "~é", "  AS  "] {
        let _ = utf8.parse::<Card>();
    }
}

#[test]
fn rules_from_json_and_compile_never_panic() {
    let seeds: Vec<Rules> = vec![
        presets::freecell(),
        presets::klondike1(),
        presets::spider(4),
        presets::pyramid(),
        presets::montana(),
        presets::la_belle_lucie(),
        presets::monte_carlo(),
        presets::poker_squares(),
        presets::cribbage_squares(),
        presets::klondike_jokers(),
    ];
    let seed_jsons: Vec<String> = seeds.iter().map(Rules::to_json).collect();
    let seed_vals: Vec<Value> = seed_jsons
        .iter()
        .map(|j| serde_json::from_str(j).unwrap())
        .collect();

    let mut rng = Rng::new(0x5EED_0001);

    // 1. Raw byte/character-level JSON mutations must never panic.
    for _ in 0..1_000 {
        let base = &seed_jsons[rng.below(seed_jsons.len() as u64) as usize];
        let mutated = mutate_json_string(&mut rng, base);
        if let Ok(rules) = Rules::from_json(&mutated) {
            let _ = Game::new(rules);
        }
    }

    // 2. Structured JSON field mutations: any rule that compiles must also deal, validate,
    //    generate legal steps, and run a bounded solve without panicking.
    for _ in 0..600 {
        let mut val = seed_vals[rng.below(seed_vals.len() as u64) as usize].clone();
        let n_muts = 1 + rng.below(3);
        for _ in 0..n_muts {
            mutate_value(&mut rng, &mut val);
        }
        let Ok(rules) = Rules::from_json(&val.to_string()) else {
            continue;
        };
        let Ok(game) = Game::new(rules) else {
            continue;
        };
        let state = game.deal(1);
        game.validate(&state)
            .expect("deal() from compiled mutated rules must be valid");
        let _ = game.legal_steps(&state);
        let _ = solve(&game, &state, &SolveOptions::default().max_states(50));
    }
}

#[test]
fn state_and_hint_json_never_panic() {
    let games = [
        Game::new(presets::freecell()).unwrap(),
        Game::new(presets::klondike1()).unwrap(),
        Game::new(presets::pyramid()).unwrap(),
        Game::new(presets::poker_squares()).unwrap(),
    ];

    let mut rng = Rng::new(0x5EED_0002);

    for game in &games {
        let base_state = game.deal(1);
        let base_json = game.state_to_json(&base_state);
        let base_val: Value = serde_json::from_str(&base_json).unwrap();

        // Raw string mutations.
        for _ in 0..300 {
            let mutated = mutate_json_string(&mut rng, &base_json);
            if let Ok(s) = game.state_from_json(&mutated) {
                game.validate(&s).unwrap();
                let _ = game.legal_steps(&s);
            }
            if let Ok(s) = game.hint_state_from_json(&mutated) {
                game.validate(&s).unwrap();
                let _ = game.legal_steps(&s);
            }
        }

        // Structured mutations including "?" and "~?" placeholders.
        for _ in 0..300 {
            let mut val = base_val.clone();
            mutate_value(&mut rng, &mut val);
            // Occasionally inject "?" / "~?" into a random card slot.
            if rng.below(2) == 0 {
                if let Some(piles_obj) = val.get_mut("piles").and_then(Value::as_object_mut) {
                    let keys: Vec<String> = piles_obj.keys().cloned().collect();
                    if !keys.is_empty() {
                        let k = &keys[rng.below(keys.len() as u64) as usize];
                        if let Some(arr) = piles_obj.get_mut(k).and_then(Value::as_array_mut) {
                            if !arr.is_empty() {
                                let pi = rng.below(arr.len() as u64) as usize;
                                if let Some(pile) = arr[pi].as_array_mut() {
                                    if !pile.is_empty() {
                                        let ci = rng.below(pile.len() as u64) as usize;
                                        pile[ci] = Value::String(
                                            if rng.below(2) == 0 { "?" } else { "~?" }.into(),
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let json = val.to_string();
            if let Ok(s) = game.state_from_json(&json) {
                game.validate(&s).unwrap();
                let _ = game.legal_steps(&s);
            }
            if let Ok(s) = game.hint_state_from_json(&json) {
                game.validate(&s).unwrap();
                let _ = game.legal_steps(&s);
            }
        }
    }
}

#[test]
fn step_json_and_play_step_never_panic() {
    let games = [
        Game::new(presets::freecell()).unwrap(),
        Game::new(presets::klondike1()).unwrap(),
        Game::new(presets::pyramid()).unwrap(),
    ];
    let adversarial_steps = [
        r#"{"type":"deal"}"#,
        r#"{"type":"redeal"}"#,
        r#"{"type":"move","from":{"group":"tableau","index":0},"to":{"group":"tableau","index":0},"count":0}"#,
        r#"{"type":"move","from":{"group":"tableau","index":0},"to":{"group":"tableau","index":1},"count":999}"#,
        r#"{"type":"move","from":{"group":"nope","index":0},"to":{"group":"tableau","index":1},"count":1}"#,
        r#"{"type":"move","from":{"group":"tableau","index":999},"to":{"group":"tableau","index":1},"count":1}"#,
        r#"{"type":"remove","piles":[]}"#,
        r#"{"type":"remove","piles":[{"group":"nope","index":0}]}"#,
        r#"{"type":"remove","piles":[{"group":"tableau","index":999},{"group":"tableau","index":0}]}"#,
        r#"{"type":"bogus"}"#,
        r#"{}"#,
        r#"null"#,
    ];

    for game in &games {
        let base = game.deal(1);
        for raw in adversarial_steps {
            if let Ok(step) = serde_json::from_str::<Step>(raw) {
                let mut s = base.clone();
                if game.play_step(&mut s, &step).is_ok() {
                    game.validate(&s).unwrap();
                }
            }
        }
    }
}

#[test]
fn adversarial_rules_and_options_never_panic_or_hang() {
    // 1. Cyclic refill_from (self-cycle and 2-group cycle) must be rejected.
    let mut self_cycle = presets::freecell();
    self_cycle.groups[2].refill_from = vec!["tableau".into()];
    assert!(Game::new(self_cycle).unwrap_err().message.contains("cycle"));

    let mut two_cycle = presets::freecell();
    two_cycle.groups[0].refill_from = vec!["tableau".into()];
    two_cycle.groups[2].refill_from = vec!["cell".into()];
    assert!(Game::new(two_cycle).unwrap_err().message.contains("cycle"));

    // 2. Out-of-range ranks in EmptyRule variants must be rejected.
    for bad_empty in [
        EmptyRule::Rank(0),
        EmptyRule::Rank(14),
        EmptyRule::Rank(255),
        EmptyRule::Ranks(vec![1, 14]),
        EmptyRule::AfterLeft { first: 0 },
        EmptyRule::AfterNeighbor { first: 99 },
    ] {
        let mut r = presets::freecell();
        r.groups[2].empty = Some(bad_empty);
        assert!(Game::new(r).unwrap_err().message.contains("1..=13"));
    }

    // 3. Out-of-range base_rank in StateData must be rejected.
    let fc = Game::new(presets::freecell()).unwrap();
    for bad_rank in [0u8, 14, 255] {
        let mut data = fc.state_to_data(&fc.deal(1));
        data.base_rank = Some(bad_rank);
        assert!(fc.state_from_data(&data).unwrap_err().0.contains("1..=13"));
    }

    // 4. Pyramid rows u16 overflow (512 * 513 / 2 wraps mod 65536 to 256).
    let mut pyr = presets::pyramid();
    pyr.groups[2].count = 256;
    pyr.groups[2].layout = Some(Layout::Pyramid { rows: 512 });
    assert!(Game::new(pyr).is_err());

    // 5. Excessive pile counts (and redeal scratch pile at boundary) must be rejected.
    let mut huge = presets::freecell();
    huge.groups[2].count = 2000;
    assert!(Game::new(huge)
        .unwrap_err()
        .message
        .contains("too many piles"));

    let mut boundary_redeal = presets::la_belle_lucie();
    boundary_redeal.groups[1].count = 1020; // 4 foundations + 1020 tableau + 1 scratch > 1024
    assert!(Game::new(boundary_redeal)
        .unwrap_err()
        .message
        .contains("too many piles"));

    // 6. Scored games with >2 jokers in Cribbage or non-monotone Poker must be rejected.
    let mut crib = presets::cribbage_squares();
    crib.pack.jokers = 3;
    assert!(Game::new(crib).unwrap_err().message.contains("jokers"));

    let mut poker = presets::poker_squares();
    poker.pack.jokers = 3;
    if let Some(sc) = &mut poker.score {
        let mut pts = PokerTable::Named(PokerScoring::American).points();
        pts.pair = 100;
        pts.two_pair = 1; // non-monotone
        sc.hands = Hands::Poker(PokerTable::Points(pts));
    }
    assert!(Game::new(poker).unwrap_err().message.contains("jokers"));

    // 7. Large CribbagePoints must not overflow during compile_score / score / maximize.
    let mut big_crib = presets::cribbage_squares();
    if let Some(sc) = &mut big_crib.score {
        if let Hands::Cribbage(ref mut cr) = sc.hands {
            cr.points.fifteen = u32::MAX;
            cr.points.pair = u32::MAX;
            cr.points.run_card = u32::MAX;
            cr.points.flush = u32::MAX;
            cr.points.heels = u32::MAX;
            cr.points.nobs = u32::MAX;
        }
    }
    let g_big = Game::new(big_crib).unwrap();
    let s_big = g_big.deal(1);
    let _ = g_big.score(&s_big);
    let _ = maximize(&g_big, &s_big, &SolveOptions::default().max_states(10));

    // 8. Huge timeout_ms must not panic on Instant overflow.
    let s = fc.deal(1);
    let _ = solve(
        &fc,
        &s,
        &SolveOptions::default().max_states(10).timeout_ms(u64::MAX),
    );

    // 9. Huge hint samples with pre-triggered cancel must return immediately without OOM.
    let cancel = std::sync::atomic::AtomicBool::new(true);
    let kl = Game::new(presets::klondike1()).unwrap();
    let ks = kl.deal(1);
    assert!(
        hint_with_cancel(&kl, &ks, &HintOptions::default().samples(u32::MAX), &cancel,).is_none()
    );
}

#[test]
fn migrate_v1_json_adversarial_and_idempotent() {
    let mut rng = Rng::new(0x5EED_0201);

    // 1. Non-object and malformed structural roots must return Err without panicking.
    for bad in [
        json!(null),
        json!(true),
        json!(42),
        json!("freecell"),
        json!([]),
        json!({"groups": "not-an-array"}),
        json!({"groups": [123]}),
        json!({"groups": [{"name": "t", "count": "four"}]}),
        json!({"groups": [], "stock": 99}),
        json!({"groups": [], "stock": []}),
    ] {
        assert!(migrate_v1_json(&bad).is_err(), "expected err for {bad}");
    }

    // 2. Wrong field types for every v1 group & stock gating key must return Err cleanly.
    let bad_group_fields: &[(&str, Value)] = &[
        ("accept_when_stock_empty", json!("yes")),
        ("accept_when_waste_empty", json!(1)),
        ("accept_only_when_empty", json!([])),
        ("accept_first_round_only", json!({})),
        ("accept_when_same_index_empty", json!(true)),
        ("accept_when_piles_full", json!("foundation")),
        ("accept_when_piles_full", json!({"group": 123})),
        (
            "accept_when_piles_full",
            json!({"group": "foundation", "piles": ["bad"]}),
        ),
        ("requires_same_index_non_empty", json!(false)),
        ("requires_same_index_groups_non_empty", json!("tableau")),
        ("requires_same_index_groups_non_empty", json!([1, 2])),
        ("min_accept_len", json!(-1)),
        ("min_accept_len", json!(70000)),
        ("from_requires_left_empty", json!(0)),
        ("empty_needs_group_empty", json!(12)),
        ("empty_requires_same_index_non_empty", json!([])),
        ("requires_prev_non_empty", json!("true")),
        ("empty_needs_first_full", json!(1)),
        ("moves_when_stock_empty", json!("no")),
        ("moves_when_any_empty", json!(false)),
        ("moves_when_same_index_empty", json!(9)),
        ("moves_when_slice_empty", json!({})),
        ("moves_when_group_cards_at_least", json!("tableau")),
        ("moves_when_group_cards_at_least", json!(["tableau"])),
        ("moves_when_group_cards_at_least", json!([1, 2])),
        ("moves_when_group_cards_at_least", json!(["tableau", -5])),
        ("moves_when_group_cards_at_least", json!(["tableau", 99999])),
        ("flip_when_any_empty", json!(true)),
        ("flip_when_same_index_full", json!(1)),
        ("flip_when_same_index_non_empty", json!([])),
        ("flip_after_prev_empty", json!("1")),
        ("flip_when_all_at_most", json!("2")),
        ("flip_when_all_at_most", json!(65536)),
        ("flip_when_dealt_out", json!(1)),
        ("refill_when_stock_at_most", json!(-2)),
        ("refill_when_empty", json!(false)),
        ("compact_when_stock_empty", json!(1)),
        // Missing group name for hooks that reference self group name:
        ("empty_needs_first_full", json!(true)),
        ("flip_when_all_at_most", json!(2)),
    ];
    for (k, v) in bad_group_fields {
        let mut group = serde_json::Map::new();
        group.insert("kind".into(), json!("tableau"));
        group.insert((*k).into(), v.clone());
        let doc = json!({ "groups": [Value::Object(group)] });
        assert!(
            migrate_v1_json(&doc).is_err(),
            "expected err for group field {k}={v}"
        );
    }

    let bad_stock_fields: &[(&str, Value)] = &[
        ("require_no_empty", json!("yes")),
        ("require_no_empty", json!(true)), // missing stock.to
        ("require_no_empty_group", json!(123)),
        ("require_group_empty", json!(false)),
        ("only_when_empty", json!(1)),
        ("only_when_empty", json!(true)), // missing stock.to
        ("only_when_empty_first_round", json!("true")),
        ("only_when_empty_first_round", json!(true)), // missing stock.to
        ("piles", json!("0")),
        ("piles", json!([70000])),
        ("piles_per_round", json!([1, 2])),
        ("piles_per_round", json!([null])),
        ("top_up_group_to", json!(["tableau"])),
        ("top_up_group_to", json!(["tableau", "2"])),
    ];
    for (k, v) in bad_stock_fields {
        let mut stock = serde_json::Map::new();
        stock.insert((*k).into(), v.clone());
        let doc = json!({
            "groups": [{"name": "tableau", "kind": "tableau", "count": 4}],
            "stock": Value::Object(stock),
        });
        assert!(
            migrate_v1_json(&doc).is_err(),
            "expected err for stock field {k}={v}"
        );
    }

    // 3. Deeply nested JSON objects inside non-gating metadata or Cond trees must not panic.
    let mut deep_meta = json!("leaf");
    for i in 0..64 {
        deep_meta = json!({ format!("k{i}"): deep_meta });
    }
    let deep_doc = json!({
        "name": "Deep",
        "extra": deep_meta,
        "groups": [{"name": "t", "kind": "tableau", "accept_when_stock_empty": true}],
        "stock": {"to": "t", "only_when_empty": true}
    });
    let migrated_deep = migrate_v1_json(&deep_doc).unwrap();
    assert_eq!(migrate_v1_json(&migrated_deep).unwrap(), migrated_deep);

    // 4. All built-in presets (already v2) must migrate idempotently.
    for p in presets::PRESETS {
        let val: Value = serde_json::from_str(&(p.rules)().to_json()).unwrap();
        let once = migrate_v1_json(&val).expect("v2 preset should migrate");
        let twice = migrate_v1_json(&once).expect("re-migration should succeed");
        assert_eq!(once, val, "preset {} changed under migrate_v1_json", p.id);
        assert_eq!(twice, once, "preset {} not idempotent", p.id);
    }

    // 5. Combined v1 + v2 keys: valid existing Cond merges cleanly, invalid existing Cond errors.
    let combined_valid = json!({
        "name": "CombinedV1V2",
        "groups": [
            {"name": "stock", "kind": "stock"},
            {"name": "waste", "kind": "waste"},
            {
                "name": "tableau",
                "kind": "tableau",
                "count": 4,
                "can_accept_if": {"all": [{"empty": "stock"}, {"latch": null}]},
                "accept_when_waste_empty": true,
                "accept_only_when_empty": true
            }
        ],
        "stock": {
            "to": "waste",
            "can_deal_if": {"round": {"cmp": "lt", "n": 3}},
            "only_when_empty": true
        }
    });
    let comb_v2 = migrate_v1_json(&combined_valid).unwrap();
    assert_eq!(migrate_v1_json(&comb_v2).unwrap(), comb_v2);
    let parsed_comb = Rules::from_json(&comb_v2.to_string()).unwrap();
    assert!(matches!(
        parsed_comb.groups[2].can_accept_if,
        Some(Cond::All(ref items)) if items.len() == 4
    ));
    assert!(matches!(
        parsed_comb.stock.as_ref().unwrap().can_deal_if,
        Some(Cond::All(ref items)) if items.len() == 2
    ));

    let combined_invalid_cond = json!({
        "groups": [{
            "name": "tableau",
            "kind": "tableau",
            "can_accept_if": {"bogus_cond": 1},
            "accept_when_stock_empty": true
        }]
    });
    assert!(migrate_v1_json(&combined_invalid_cond).is_err());

    // 6. Randomized mutations over v1+v2 JSON: never panic, and any Ok result is idempotent.
    let mut v1_base = json!({
        "name": "FuzzV1",
        "groups": [
            {"name": "stock", "kind": "stock"},
            {"name": "waste", "kind": "waste"},
            {"name": "foundation", "kind": "foundation", "count": 4, "accept_when_stock_empty": true},
            {
                "name": "tableau",
                "kind": "tableau",
                "count": 4,
                "accept_when_same_index_empty": "foundation",
                "moves_when_group_cards_at_least": ["foundation", 2],
                "flip_after_prev_empty": true,
                "refill_when_stock_at_most": 5,
                "compact_when_stock_empty": true
            }
        ],
        "stock": {
            "to": "tableau",
            "piles": [0, 1],
            "require_no_empty": true
        }
    });
    for _ in 0..500 {
        let mut candidate = v1_base.clone();
        for _ in 0..1 + rng.below(3) {
            mutate_value(&mut rng, &mut candidate);
        }
        if let Ok(m1) = migrate_v1_json(&candidate) {
            let m2 = migrate_v1_json(&m1).expect("migrated value must re-migrate idempotently");
            assert_eq!(m1, m2);
        }
        // Also test raw JSON string mutations fed into serde_json -> migrate_v1_json.
        let raw = mutate_json_string(&mut rng, &v1_base.to_string());
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            if let Ok(m1) = migrate_v1_json(&val) {
                let m2 = migrate_v1_json(&m1).expect("migrated mutated JSON must be idempotent");
                assert_eq!(m1, m2);
            }
        }
        v1_base = json!({
            "name": "FuzzV1",
            "groups": [
                {"name": "stock", "kind": "stock"},
                {"name": "waste", "kind": "waste"},
                {"name": "tableau", "kind": "tableau", "count": 4, "accept_when_stock_empty": true}
            ],
            "stock": {"to": "waste", "only_when_empty": true}
        });
    }
}

fn gen_random_target(rng: &mut Rng, group_names: &[&str], slice_ok: &[&str]) -> Target {
    let pick =
        |rng: &mut Rng, list: &[&str]| list[rng.below(list.len() as u64) as usize].to_string();
    match rng.below(12) {
        0 => Target::SelfPile,
        1 => Target::PrevPile,
        2 => Target::NextPile,
        3 => Target::Stock,
        4 => Target::Waste,
        5 => Target::SourceLeft,
        6 => Target::Group(pick(rng, group_names)),
        7 => Target::AnyIn(pick(rng, group_names)),
        8 => Target::AllIn(pick(rng, group_names)),
        9 => Target::SameIndex(pick(rng, group_names)),
        10 if !slice_ok.is_empty() => Target::Slice(pick(rng, slice_ok)),
        10 => Target::SelfPile,
        _ => Target::Pile {
            group: pick(rng, group_names),
            pile: 0,
        },
    }
}

fn gen_random_cmp(rng: &mut Rng) -> Cmp {
    match rng.below(6) {
        0 => Cmp::Eq,
        1 => Cmp::Ne,
        2 => Cmp::Lt,
        3 => Cmp::Le,
        4 => Cmp::Gt,
        _ => Cmp::Ge,
    }
}

fn gen_random_cond(rng: &mut Rng, depth: usize, group_names: &[&str], slice_ok: &[&str]) -> Cond {
    if depth == 0 || rng.below(3) == 0 {
        return match rng.below(11) {
            0 => Cond::Empty(gen_random_target(rng, group_names, slice_ok)),
            1 => Cond::NonEmpty(gen_random_target(rng, group_names, slice_ok)),
            2 => Cond::Full(gen_random_target(rng, group_names, slice_ok)),
            3 => Cond::CardCount {
                target: gen_random_target(rng, group_names, slice_ok),
                cmp: gen_random_cmp(rng),
                n: rng.below(20) as usize,
            },
            4 => Cond::MaxPileLen {
                group: group_names[rng.below(group_names.len() as u64) as usize].to_string(),
                cmp: gen_random_cmp(rng),
                n: rng.below(15) as usize,
            },
            5 => Cond::Round {
                cmp: gen_random_cmp(rng),
                n: rng.below(5) as u32,
            },
            6 => Cond::StockCards {
                cmp: gen_random_cmp(rng),
                n: rng.below(30) as usize,
            },
            7 => Cond::Aux {
                slot: rng.below(2) as u8,
                cmp: gen_random_cmp(rng),
                n: (rng.below(11) as i16) - 5,
            },
            8 => Cond::Latch,
            9 => Cond::From(gen_random_target(rng, group_names, slice_ok)),
            _ => Cond::PileIndex {
                cmp: gen_random_cmp(rng),
                n: rng.below(10) as usize,
            },
        };
    }

    match rng.below(3) {
        0 => Cond::Not(Box::new(gen_random_cond(
            rng,
            depth - 1,
            group_names,
            slice_ok,
        ))),
        1 => {
            let k = rng.below(4) as usize;
            Cond::All(
                (0..k)
                    .map(|_| gen_random_cond(rng, depth - 1, group_names, slice_ok))
                    .collect(),
            )
        }
        _ => {
            let k = rng.below(4) as usize;
            Cond::Any(
                (0..k)
                    .map(|_| gen_random_cond(rng, depth - 1, group_names, slice_ok))
                    .collect(),
            )
        }
    }
}

#[test]
fn cond_dsl_adversarial_compile_and_randomized_eval() {
    // 1. Malformed Cond / Target / Cmp JSON deserialization must fail without panicking.
    let malformed_conds = [
        r#"null"#,
        r#"true"#,
        r#"42"#,
        r#""latch""#, // unit variant serializes as {"latch": null} or wait—check invalid shapes
        r#"{"unknown_op": "stock"}"#,
        r#"{"round": {"cmp": "invalid_cmp", "n": 0}}"#,
        r#"{"round": {"cmp": "eq", "n": -1}}"#,
        r#"{"round": {"cmp": "eq", "n": 99999999999999999999}}"#,
        r#"{"aux": {"slot": 0, "cmp": "eq", "n": 99999}}"#,
        r#"{"card_count": {"target": "bogus_target", "cmp": "eq", "n": 0}}"#,
        r#"{"card_count": {"target": "self_pile", "cmp": "eq", "n": -5}}"#,
        r#"{"empty": {"pile": {"group": "tableau", "pile": -1}}}"#,
        r#"{"empty": {"pile": {"group": "tableau", "pile": 70000}}}"#,
        r#"{"not": "not_a_cond"}"#,
        r#"{"all": "not_a_vec"}"#,
        r#"{"any": [1, 2, 3]}"#,
    ];
    for raw in malformed_conds {
        let _ = serde_json::from_str::<Cond>(raw);
        let _ = serde_json::from_str::<Target>(raw);
        let _ = serde_json::from_str::<Cmp>(raw);
    }

    // 2. Empty All([]) and Any([]) semantics and JSON round-trip.
    let kl = Game::new(presets::klondike1()).unwrap();
    let ks = kl.deal(1);
    let c_all_empty = Cond::All(vec![]);
    let c_any_empty = Cond::Any(vec![]);
    assert_eq!(
        serde_json::from_str::<Cond>(&serde_json::to_string(&c_all_empty).unwrap()).unwrap(),
        c_all_empty
    );
    assert_eq!(
        serde_json::from_str::<Cond>(&serde_json::to_string(&c_any_empty).unwrap()).unwrap(),
        c_any_empty
    );
    let cc_all = CompiledCond::compile(&kl, 3, &c_all_empty).unwrap();
    let cc_any = CompiledCond::compile(&kl, 3, &c_any_empty).unwrap();
    assert!(cc_all.eval(&kl, &ks, 2, None));
    assert!(!cc_any.eval(&kl, &ks, 2, None));

    // 3. Deeply nested Not / All / Any trees round-trip, compile, and evaluate without overflow.
    let mut deep = Cond::Empty(Target::Stock);
    for i in 0..48 {
        deep = match i % 3 {
            0 => Cond::Not(Box::new(deep)),
            1 => Cond::All(vec![deep, Cond::Round { cmp: Cmp::Ge, n: 0 }]),
            _ => Cond::Any(vec![Cond::Latch, deep]),
        };
    }
    let deep_json = serde_json::to_string(&deep).unwrap();
    let deep_back: Cond = serde_json::from_str(&deep_json).unwrap();
    assert_eq!(deep_back, deep);
    let compiled_deep = CompiledCond::compile(&kl, 3, &deep_back).unwrap();
    let _ = compiled_deep.eval(&kl, &ks, 2, Some(0));

    // 4. Out-of-range group indices, nonexistent group names, out-of-range pile indices,
    //    incompatible slice / same_index / aux slot must return Err cleanly.
    assert!(CompiledCond::compile(&kl, 999, &Cond::Latch).is_err());
    assert!(CompiledCond::compile(&kl, usize::MAX, &Cond::Latch).is_err());
    for bad_cond in [
        Cond::Empty(Target::Group("missing_group".into())),
        Cond::NonEmpty(Target::AnyIn("missing_group".into())),
        Cond::Full(Target::AllIn("missing_group".into())),
        Cond::Empty(Target::SameIndex("missing_group".into())),
        Cond::Empty(Target::Slice("missing_group".into())),
        Cond::MaxPileLen {
            group: "missing_group".into(),
            cmp: Cmp::Eq,
            n: 0,
        },
        Cond::Empty(Target::Pile {
            group: "tableau".into(),
            pile: u16::MAX,
        }),
        Cond::Empty(Target::Pile {
            group: "tableau".into(),
            pile: 7,
        }),
        // tableau has 7 piles, foundation has 4 piles -> 4 is not a nonzero multiple of 7.
        Cond::Empty(Target::Slice("foundation".into())),
        Cond::Aux {
            slot: 2,
            cmp: Cmp::Eq,
            n: 0,
        },
        Cond::Aux {
            slot: 255,
            cmp: Cmp::Ne,
            n: i16::MIN,
        },
    ] {
        assert!(
            CompiledCond::compile(&kl, 3, &bad_cond).is_err(),
            "expected compile err for {bad_cond:?}"
        );
        let mut r = presets::klondike1();
        r.groups[3].can_accept_if = Some(bad_cond);
        assert!(Game::new(r).is_err());
    }

    // 5. Randomly generated valid v2 Cond rules compile, deal, validate, legal_steps, play_step,
    //    and solve without panicking.
    let mut rng = Rng::new(0x5EED_0202);
    for i in 0..120 {
        let mut r = if i % 2 == 0 {
            presets::klondike1()
        } else {
            let mut fc = presets::freecell();
            fc.groups[2].can_accept_if = None;
            fc
        };
        let names: Vec<&str> = r.groups.iter().map(|g| g.name.as_str()).collect();
        let target_gi = r.groups.len() - 1;
        let self_count = r.groups[target_gi].count;
        let slice_ok: Vec<&str> = r
            .groups
            .iter()
            .filter(|g| self_count > 0 && g.count > 0 && g.count % self_count == 0)
            .map(|g| g.name.as_str())
            .collect();

        let hook_slot = rng.below(7);
        let cond = gen_random_cond(&mut rng, 3, &names, &slice_ok);
        let cond2 = (i % 4 == 0).then(|| gen_random_cond(&mut rng, 2, &names, &slice_ok));
        match hook_slot {
            0 => r.groups[target_gi].can_accept_if = Some(cond),
            1 => r.groups[target_gi].can_empty_accept_if = Some(cond),
            2 => r.groups[target_gi].can_leave_if = Some(cond),
            3 => r.groups[target_gi].flip_if = Some(cond),
            4 => r.groups[target_gi].refill_if = Some(cond),
            5 => r.groups[target_gi].compact_if = Some(cond),
            _ => {
                if let Some(st) = r.stock.as_mut() {
                    st.can_deal_if = Some(cond);
                } else {
                    r.groups[0].can_accept_if = Some(cond);
                }
            }
        }
        // Also stress a second random hook at once on every 4th iteration.
        if let Some(c2) = cond2 {
            r.groups[0].can_leave_if = Some(c2);
        }

        let json = r.to_json();
        let parsed = Rules::from_json(&json).expect("valid Cond rules must round-trip JSON");
        let game = Game::new(parsed).expect("generated valid Cond rules must compile");
        let mut state = game.deal(i as u64 + 1);
        game.validate(&state).unwrap();
        let steps = game.legal_steps(&state);
        if let Some(step) = steps.first() {
            game.play_step(&mut state, step).unwrap();
            game.validate(&state).unwrap();
        }
        let _ = solve(&game, &state, &SolveOptions::default().max_states(50));
    }
}

#[test]
fn board_arena_and_hashing_consistency_adversarial() {
    let mut rng = Rng::new(0x5EED_0203);
    let games = [
        Game::new(presets::freecell()).unwrap(),
        Game::new(presets::klondike1()).unwrap(),
        Game::new(presets::klondike_jokers()).unwrap(),
        Game::new(presets::canfield()).unwrap(),
        Game::new(presets::spider(4)).unwrap(),
        Game::new(presets::pyramid()).unwrap(),
        Game::new(presets::la_belle_lucie()).unwrap(),
    ];

    for game in &games {
        let mut arena = BoardArena::new(game.num_piles());
        let mut arena_copy = BoardArena::with_capacity(game.num_piles(), 4, 60);
        let mut board = Board::from_state(&game.deal(1));
        let mut states = Vec::new();

        // Normal deals + short random walks.
        for seed in 1..=4u64 {
            let mut s = game.deal(seed);
            states.push(s.clone());
            for _ in 0..5 {
                let steps = game.legal_steps(&s);
                if steps.is_empty() {
                    break;
                }
                let step = &steps[rng.below(steps.len() as u64) as usize];
                if game.play_step(&mut s, step).is_ok() {
                    states.push(s.clone());
                }
            }
        }

        // Adversarial edge-case states preserving num_piles:
        // - all piles empty
        // - all 54 cards (including face-up/down jokers) crammed onto pile 0
        // - extreme metadata (redeals_used=u32::MAX, base_rank=Some(13), aux=[i16::MIN, i16::MAX])
        let n = game.num_piles();
        let mut empty_state = game.deal(1);
        for p in &mut empty_state.piles {
            p.clear();
        }
        empty_state.redeals_used = u32::MAX;
        empty_state.base_rank = Some(13);
        empty_state.seed = u64::MAX;
        empty_state.aux = [i16::MIN, i16::MAX];
        states.push(empty_state);

        let mut pile0_heavy = game.deal(2);
        let mut all_cards: Vec<Card> = pile0_heavy.piles.iter().flatten().copied().collect();
        all_cards.push(Card::joker());
        all_cards.push(Card::joker().down());
        for p in &mut pile0_heavy.piles {
            p.clear();
        }
        pile0_heavy.piles[0] = all_cards;
        pile0_heavy.redeals_used = 0;
        pile0_heavy.base_rank = None;
        pile0_heavy.seed = 0;
        pile0_heavy.aux = [0, -1];
        states.push(pile0_heavy);

        let mut last_heavy = game.deal(3);
        let tail_cards: Vec<Card> = last_heavy.piles.iter().flatten().copied().collect();
        for p in &mut last_heavy.piles {
            p.clear();
        }
        last_heavy.piles[n - 1] = tail_cards;
        last_heavy.base_rank = Some(1);
        last_heavy.aux = [32767, -32768];
        states.push(last_heavy);

        let mut ids = Vec::with_capacity(states.len());
        let mut h_state = BenchHasher::new(game);
        let mut h_board = BenchHasher::new(game);

        for s in &states {
            // Board::from_state / to_state / sync_from_state / sync_to_state round-trips.
            let b_fresh = Board::from_state(s);
            assert_eq!(b_fresh.to_state(), *s);
            board.sync_from_state(s);
            assert_eq!(board, b_fresh);
            assert_eq!(board.num_piles(), s.piles.len());
            for (pi, pile) in s.piles.iter().enumerate() {
                assert_eq!(board.pile(pi), pile.as_slice());
                assert_eq!(board.pile_len(pi), pile.len());
                assert_eq!(board.is_empty(pi), pile.is_empty());
                assert_eq!(board.top(pi), pile.last().copied());
            }
            let mut restored_via_board = states[0].clone();
            board.sync_to_state(&mut restored_via_board);
            assert_eq!(restored_via_board, *s);

            // BoardArena push_state / copy_from / restore_into round-trips.
            let id = arena.push_state(s);
            ids.push(id);
            let copy_id = arena_copy.copy_from(&arena, id);
            let mut from_arena = states[0].clone();
            let mut from_copy = states[0].clone();
            arena.restore_into(id, &mut from_arena);
            arena_copy.restore_into(copy_id, &mut from_copy);
            assert_eq!(from_arena.piles, s.piles);
            assert_eq!(from_arena.redeals_used, s.redeals_used);
            assert_eq!(from_arena.base_rank, s.base_rank);
            assert_eq!(from_arena.aux, s.aux);
            assert_eq!(from_copy.piles, s.piles);
            assert_eq!(from_copy.redeals_used, s.redeals_used);
            assert_eq!(from_copy.base_rank, s.base_rank);
            assert_eq!(from_copy.aux, s.aux);

            // Hashing consistency across prefix and fast modes, State vs Board.
            h_state.set_use_prefix(true);
            h_board.set_use_prefix(true);
            h_state.forget_all();
            h_board.forget_all();
            let hs_pref = h_state.hash_state(s);
            let hb_pref = h_board.hash_board(&board);
            assert_eq!(hs_pref, hb_pref, "prefix hash mismatch in {}", game.name());

            h_state.set_use_prefix(false);
            h_board.set_use_prefix(false);
            h_state.forget_all();
            h_board.forget_all();
            let hs_fast = h_state.hash_state(s);
            let hb_fast = h_board.hash_board(&board);
            assert_eq!(hs_fast, hb_fast, "fast hash mismatch in {}", game.name());
        }

        // Permutation invariance for symmetric groups (e.g. FreeCell's cells and foundations).
        if game.name() == "FreeCell" {
            let mut s1 = game.deal(42);
            // Put two cards in cells 0 and 1, then swap cells 0..4.
            let c0 = s1.piles[8].pop().unwrap();
            let c1 = s1.piles[9].pop().unwrap();
            s1.piles[0].push(c0);
            s1.piles[1].push(c1);
            let mut s2 = s1.clone();
            s2.piles.swap(0, 3);
            s2.piles.swap(1, 2);
            let b1 = Board::from_state(&s1);
            let b2 = Board::from_state(&s2);
            h_state.set_use_prefix(true);
            h_board.set_use_prefix(true);
            h_state.forget_all();
            h_board.forget_all();
            assert_eq!(h_state.hash_state(&s1), h_state.hash_state(&s2));
            assert_eq!(h_board.hash_board(&b1), h_board.hash_board(&b2));
            assert_eq!(h_state.hash_state(&s1), h_board.hash_board(&b2));
        }

        // Random-order arena restore verification, then clear + reuse.
        for &id in ids.iter().rev() {
            let s = &states[id as usize];
            let mut out = states[0].clone();
            arena.restore_into(id, &mut out);
            assert_eq!(out.piles, s.piles);
        }
        arena.clear();
        let id0 = arena.push_state(&states[0]);
        assert_eq!(id0, 0);
    }
}

#[test]
fn protocol_helpers_malformed_inputs_never_panic() {
    let mut rng = Rng::new(0x5EED_0204);

    // 1. Edge-case strings and invalid values across all protocol parsers.
    let edge_inputs = [
        "",
        "   \t\n ",
        "null",
        "true",
        "false",
        "0",
        "-1",
        "1e999",
        "[]",
        "{}",
        "\"\"",
        "{\"max_states\": -1}",
        "{\"max_states\": \"many\"}",
        "{\"strategy\": \"bogus\"}",
        "[\"ZZ\"]",
        "[123]",
        "[null]",
        "[\"AS\", \"\"]",
        "[\"10S\", \"~?\"]",
        "{\"type\": \"deal\"}",
        "{\"type\": \"move\", \"from\": {\"group\": \"t\", \"index\": -1}, \"to\": {\"group\": \"t\", \"index\": 0}, \"count\": 1}",
        "{\"type\": \"unknown\"}",
        "♠♥♦♣",
    ];
    for s in edge_inputs {
        let _ = parse_opts_json::<SolveOptions>(Some(s));
        let _ = parse_opts_json::<HintOptions>(Some(s));
        let _ = parse_opts_json::<GradeOptions>(Some(s));
        let _ = parse_cards_json(s);
        let _ = format_step_json(s);
        let _ = parse_strategy(s);
    }
    assert!(parse_opts_json::<SolveOptions>(None).is_ok());
    assert!(parse_opts_json::<SolveOptions>(Some("  \n\t ")).is_ok());
    assert!(parse_cards_json("[]").unwrap().is_empty());

    // 2. Random ASCII & mutated JSON inputs must never panic.
    let valid_opts =
        r#"{"strategy":"auto","max_states":100,"timeout_ms":500,"autoplay":true,"shorten":false}"#;
    let valid_cards = r#"["AS","10H","KD","~7C","?"]"#;
    let valid_step = r#"{"type":"move","from":{"group":"tableau","index":0},"to":{"group":"foundation","index":1},"count":1}"#;

    for _ in 0..1_000 {
        let ascii = random_ascii(&mut rng, 48);
        let _ = parse_opts_json::<SolveOptions>(Some(&ascii));
        let _ = parse_cards_json(&ascii);
        let _ = format_step_json(&ascii);
        let _ = parse_strategy(&ascii);

        let m_opts = mutate_json_string(&mut rng, valid_opts);
        let _ = parse_opts_json::<SolveOptions>(Some(&m_opts));

        let m_cards = mutate_json_string(&mut rng, valid_cards);
        let _ = parse_cards_json(&m_cards);

        let m_step = mutate_json_string(&mut rng, valid_step);
        let _ = format_step_json(&m_step);
    }
}
