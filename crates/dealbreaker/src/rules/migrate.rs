//! Standalone v1-to-v2 rules JSON converter.
//!
//! [`Rules::from_json`](super::Rules::from_json) strictly parses v2 JSON with no v1 fallback.
//! This module translates v1 JSON documents (containing the legacy one-off gating fields on
//! `groups[*]` and `stock`) into v2 JSON using [`Cond`] hooks.

use std::collections::HashMap;

use serde_json::{Map, Value};

use super::cond::{Cmp, Cond, Target};

/// Migrate a v1 rules JSON value into v2 format.
///
/// Legacy gating fields on `groups[*]` and `stock` are converted into `Cond` expressions on
/// `can_accept_if`, `can_empty_accept_if`, `can_leave_if`, `flip_if`, `refill_if`, `compact_if`,
/// and `can_deal_if`, and the legacy fields are removed. Migrating an already-v2 JSON value is
/// idempotent.
pub fn migrate_v1_json(v1: &Value) -> Result<Value, String> {
    let mut out = v1.clone();
    let root = out
        .as_object_mut()
        .ok_or_else(|| "expected top-level rules JSON object".to_string())?;

    let group_counts = collect_group_counts(root.get("groups"))?;

    if let Some(groups_val) = root.get_mut("groups") {
        let groups = groups_val
            .as_array_mut()
            .ok_or_else(|| "\"groups\" must be a JSON array".to_string())?;
        for (idx, g_val) in groups.iter_mut().enumerate() {
            let g = g_val
                .as_object_mut()
                .ok_or_else(|| format!("groups[{idx}] must be a JSON object"))?;
            migrate_group(g, idx)?;
        }
    }

    if let Some(stock_val) = root.get_mut("stock") {
        if !stock_val.is_null() {
            let stock = stock_val
                .as_object_mut()
                .ok_or_else(|| "\"stock\" must be a JSON object".to_string())?;
            migrate_stock(stock, &group_counts)?;
        }
    }

    Ok(out)
}

fn collect_group_counts(groups_val: Option<&Value>) -> Result<HashMap<String, usize>, String> {
    let mut counts = HashMap::new();
    let Some(val) = groups_val else {
        return Ok(counts);
    };
    if val.is_null() {
        return Ok(counts);
    }
    let arr = val
        .as_array()
        .ok_or_else(|| "\"groups\" must be a JSON array".to_string())?;
    for (idx, item) in arr.iter().enumerate() {
        let obj = item
            .as_object()
            .ok_or_else(|| format!("groups[{idx}] must be a JSON object"))?;
        if let Some(name) = obj.get("name").and_then(Value::as_str) {
            let count = match obj.get("count") {
                None | Some(Value::Null) => 1,
                Some(v) => v
                    .as_u64()
                    .ok_or_else(|| format!("groups[{idx}].count must be an integer"))?
                    as usize,
            };
            counts.insert(name.to_string(), count);
        }
    }
    Ok(counts)
}

fn migrate_group(g: &mut Map<String, Value>, idx: usize) -> Result<(), String> {
    let ctx = format!("groups[{idx}]");
    let self_name = g.get("name").and_then(Value::as_str).map(str::to_string);

    // 1. can_accept_if
    let mut accept = Vec::new();
    if take_bool(g, "accept_when_stock_empty", &ctx)? {
        accept.push(Cond::Empty(Target::Stock));
    }
    if take_bool(g, "accept_when_waste_empty", &ctx)? {
        accept.push(Cond::Empty(Target::Waste));
    }
    if take_bool(g, "accept_only_when_empty", &ctx)? {
        accept.push(Cond::Empty(Target::SelfPile));
    }
    if take_bool(g, "accept_first_round_only", &ctx)? {
        accept.push(Cond::Round { cmp: Cmp::Eq, n: 0 });
    }
    if let Some(grp) = take_opt_string(g, "accept_when_same_index_empty", &ctx)? {
        accept.push(Cond::Any(vec![
            Cond::From(Target::SameIndex(grp.clone())),
            Cond::Empty(Target::SameIndex(grp)),
        ]));
    }
    if let Some((grp, piles)) = take_piles_full(g, "accept_when_piles_full", &ctx)? {
        if piles.is_empty() {
            accept.push(Cond::Full(Target::AllIn(grp)));
        } else {
            for pile in piles {
                accept.push(Cond::Full(Target::Pile {
                    group: grp.clone(),
                    pile,
                }));
            }
        }
    }
    if let Some(grp) = take_opt_string(g, "requires_same_index_non_empty", &ctx)? {
        accept.push(Cond::NonEmpty(Target::SameIndex(grp)));
    }
    for grp in take_string_vec(g, "requires_same_index_groups_non_empty", &ctx)? {
        accept.push(Cond::NonEmpty(Target::SameIndex(grp)));
    }
    if let Some(n) = take_opt_u16(g, "min_accept_len", &ctx)? {
        accept.push(Cond::CardCount {
            target: Target::SelfPile,
            cmp: Cmp::Ge,
            n: n as usize,
        });
    }
    if take_bool(g, "from_requires_left_empty", &ctx)? {
        accept.push(Cond::Empty(Target::SourceLeft));
    }
    merge_cond_field(g, "can_accept_if", accept, &ctx)?;

    // 2. can_empty_accept_if
    let mut empty_accept = Vec::new();
    if let Some(grp) = take_opt_string(g, "empty_needs_group_empty", &ctx)? {
        empty_accept.push(Cond::Any(vec![
            Cond::Not(Box::new(Cond::From(Target::Waste))),
            Cond::Empty(Target::AllIn(grp)),
        ]));
    }
    if let Some(grp) = take_opt_string(g, "empty_requires_same_index_non_empty", &ctx)? {
        empty_accept.push(Cond::NonEmpty(Target::SameIndex(grp)));
    }
    if take_bool(g, "requires_prev_non_empty", &ctx)? {
        empty_accept.push(Cond::Any(vec![
            Cond::PileIndex { cmp: Cmp::Eq, n: 0 },
            Cond::NonEmpty(Target::PrevPile),
        ]));
    }
    if take_bool(g, "empty_needs_first_full", &ctx)? {
        let name = self_name
            .clone()
            .ok_or_else(|| format!("{ctx}.name is required to migrate empty_needs_first_full"))?;
        empty_accept.push(Cond::Full(Target::Pile {
            group: name,
            pile: 0,
        }));
    }
    merge_cond_field(g, "can_empty_accept_if", empty_accept, &ctx)?;

    // 3. can_leave_if
    let mut leave = Vec::new();
    if take_bool(g, "moves_when_stock_empty", &ctx)? {
        leave.push(Cond::Empty(Target::Stock));
    }
    if let Some(grp) = take_opt_string(g, "moves_when_any_empty", &ctx)? {
        leave.push(Cond::Empty(Target::AnyIn(grp)));
    }
    if let Some(grp) = take_opt_string(g, "moves_when_same_index_empty", &ctx)? {
        leave.push(Cond::Empty(Target::SameIndex(grp)));
    }
    if let Some(grp) = take_opt_string(g, "moves_when_slice_empty", &ctx)? {
        leave.push(Cond::Empty(Target::Slice(grp)));
    }
    if let Some((grp, n)) = take_group_count_pair(g, "moves_when_group_cards_at_least", &ctx)? {
        leave.push(Cond::CardCount {
            target: Target::Group(grp),
            cmp: Cmp::Ge,
            n: n as usize,
        });
    }
    merge_cond_field(g, "can_leave_if", leave, &ctx)?;

    // 4. flip_if
    let mut flip = Vec::new();
    if let Some(grp) = take_opt_string(g, "flip_when_any_empty", &ctx)? {
        flip.push(Cond::Empty(Target::AnyIn(grp)));
    }
    if let Some(grp) = take_opt_string(g, "flip_when_same_index_full", &ctx)? {
        flip.push(Cond::Full(Target::SameIndex(grp)));
    }
    if let Some(grp) = take_opt_string(g, "flip_when_same_index_non_empty", &ctx)? {
        flip.push(Cond::NonEmpty(Target::SameIndex(grp)));
    }
    if take_bool(g, "flip_after_prev_empty", &ctx)? {
        flip.push(Cond::Any(vec![
            Cond::PileIndex { cmp: Cmp::Eq, n: 0 },
            Cond::Empty(Target::PrevPile),
        ]));
    }
    if let Some(n) = take_opt_u16(g, "flip_when_all_at_most", &ctx)? {
        let name = self_name
            .clone()
            .ok_or_else(|| format!("{ctx}.name is required to migrate flip_when_all_at_most"))?;
        flip.push(Cond::MaxPileLen {
            group: name,
            cmp: Cmp::Le,
            n: n as usize,
        });
    }
    if take_bool(g, "flip_when_dealt_out", &ctx)? {
        flip.push(Cond::Empty(Target::Stock));
        flip.push(Cond::Empty(Target::Waste));
    }
    merge_cond_field(g, "flip_if", flip, &ctx)?;

    // 5. refill_if
    let mut refill = Vec::new();
    if let Some(n) = take_opt_u16(g, "refill_when_stock_at_most", &ctx)? {
        refill.push(Cond::StockCards {
            cmp: Cmp::Le,
            n: n as usize,
        });
    }
    if let Some(grp) = take_opt_string(g, "refill_when_empty", &ctx)? {
        refill.push(Cond::Empty(Target::AllIn(grp)));
    }
    merge_cond_field(g, "refill_if", refill, &ctx)?;

    // 6. compact_if
    let mut compact = Vec::new();
    if take_bool(g, "compact_when_stock_empty", &ctx)? {
        compact.push(Cond::Empty(Target::Stock));
    }
    merge_cond_field(g, "compact_if", compact, &ctx)?;

    Ok(())
}

fn migrate_stock(
    stock: &mut Map<String, Value>,
    group_counts: &HashMap<String, usize>,
) -> Result<(), String> {
    let ctx = "stock";

    let to = stock.get("to").and_then(Value::as_str).map(str::to_string);
    let piles = opt_u16_vec(stock.get("piles"), "stock.piles")?;
    let piles_per_round = opt_u16_matrix(stock.get("piles_per_round"), "stock.piles_per_round")?;
    let final_to_count = stock
        .get("final_to")
        .and_then(Value::as_str)
        .map(|name| group_counts.get(name).copied().unwrap_or(1));
    let top_up_bypass =
        peek_group_count_pair(stock.get("top_up_group_to"), "stock.top_up_group_to")?.map(
            |(grp, n)| Cond::CardCount {
                target: Target::AnyIn(grp),
                cmp: Cmp::Lt,
                n: n as usize,
            },
        );

    let mut deal = Vec::new();

    if take_bool(stock, "require_no_empty", ctx)? {
        let target_group = to
            .clone()
            .ok_or_else(|| "stock.to is required to migrate require_no_empty".to_string())?;
        let mut cond = targets_cond(&target_group, piles.as_deref(), &piles_per_round, |t| {
            Cond::NonEmpty(t)
        });
        if let Some(ft_len) = final_to_count {
            cond = or_cond(
                Cond::StockCards {
                    cmp: Cmp::Le,
                    n: ft_len,
                },
                cond,
            );
        }
        if let Some(ref bypass) = top_up_bypass {
            cond = or_cond(bypass.clone(), cond);
        }
        deal.push(cond);
    }

    if let Some(grp) = take_opt_string(stock, "require_no_empty_group", ctx)? {
        deal.push(Cond::NonEmpty(Target::AllIn(grp)));
    }
    if let Some(grp) = take_opt_string(stock, "require_group_empty", ctx)? {
        deal.push(Cond::Empty(Target::AllIn(grp)));
    }

    if take_bool(stock, "only_when_empty", ctx)? {
        let target_group = to
            .clone()
            .ok_or_else(|| "stock.to is required to migrate only_when_empty".to_string())?;
        let mut cond = targets_cond(&target_group, piles.as_deref(), &piles_per_round, |t| {
            Cond::Empty(t)
        });
        if let Some(ref bypass) = top_up_bypass {
            cond = or_cond(bypass.clone(), cond);
        }
        deal.push(cond);
    }

    if take_bool(stock, "only_when_empty_first_round", ctx)? {
        let target_group = to.clone().ok_or_else(|| {
            "stock.to is required to migrate only_when_empty_first_round".to_string()
        })?;
        let empty_cond = targets_cond(&target_group, piles.as_deref(), &piles_per_round, |t| {
            Cond::Empty(t)
        });
        let mut cond = or_cond(Cond::Round { cmp: Cmp::Ne, n: 0 }, empty_cond);
        if let Some(ref bypass) = top_up_bypass {
            cond = or_cond(bypass.clone(), cond);
        }
        deal.push(cond);
    }

    merge_cond_field(stock, "can_deal_if", deal, ctx)?;
    Ok(())
}

/// Build a condition across stock deal targets (`piles_per_round`, `piles`, or all piles of `to`).
fn targets_cond(
    group: &str,
    piles: Option<&[u16]>,
    piles_per_round: &[Vec<u16>],
    pred: impl Fn(Target) -> Cond,
) -> Cond {
    let for_piles = |ps: &[u16]| -> Cond {
        let items: Vec<Cond> = ps
            .iter()
            .map(|&pile| {
                pred(Target::Pile {
                    group: group.to_string(),
                    pile,
                })
            })
            .collect();
        match items.len() {
            0 => pred(Target::AllIn(group.to_string())),
            1 => items.into_iter().next().unwrap(),
            _ => Cond::All(items),
        }
    };

    if !piles_per_round.is_empty() {
        let last = piles_per_round.len() - 1;
        let branches: Vec<Cond> = piles_per_round
            .iter()
            .enumerate()
            .map(|(i, ps)| {
                let round_cond = Cond::Round {
                    cmp: if i == last { Cmp::Ge } else { Cmp::Eq },
                    n: i as u32,
                };
                Cond::All(vec![round_cond, for_piles(ps)])
            })
            .collect();
        if branches.len() == 1 {
            for_piles(&piles_per_round[0])
        } else {
            Cond::Any(branches)
        }
    } else if let Some(ps) = piles.filter(|ps| !ps.is_empty()) {
        for_piles(ps)
    } else {
        pred(Target::AllIn(group.to_string()))
    }
}

fn or_cond(a: Cond, b: Cond) -> Cond {
    let mut items = Vec::new();
    for c in [a, b] {
        match c {
            Cond::Any(inner) => items.extend(inner),
            other => items.push(other),
        }
    }
    Cond::Any(items)
}

fn merge_cond_field(
    obj: &mut Map<String, Value>,
    key: &str,
    additions: Vec<Cond>,
    ctx: &str,
) -> Result<(), String> {
    if additions.is_empty() {
        return Ok(());
    }
    let mut items = Vec::new();
    if let Some(existing) = obj.get(key) {
        if !existing.is_null() {
            let parsed: Cond = serde_json::from_value(existing.clone())
                .map_err(|e| format!("{ctx}.{key}: invalid existing condition: {e}"))?;
            push_flattened_all(&mut items, parsed);
        }
    }
    for cond in additions {
        push_flattened_all(&mut items, cond);
    }
    let combined = match items.len() {
        0 => return Ok(()),
        1 => items.into_iter().next().unwrap(),
        _ => Cond::All(items),
    };
    let val = serde_json::to_value(combined)
        .map_err(|e| format!("{ctx}.{key}: failed to serialize condition: {e}"))?;
    obj.insert(key.to_string(), val);
    Ok(())
}

fn push_flattened_all(out: &mut Vec<Cond>, cond: Cond) {
    match cond {
        Cond::All(inner) => {
            for item in inner {
                push_flattened_all(out, item);
            }
        }
        other => out.push(other),
    }
}

fn take_bool(obj: &mut Map<String, Value>, key: &str, ctx: &str) -> Result<bool, String> {
    match obj.remove(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(b),
        Some(_) => Err(format!("{ctx}.{key} must be a boolean")),
    }
}

fn take_opt_string(
    obj: &mut Map<String, Value>,
    key: &str,
    ctx: &str,
) -> Result<Option<String>, String> {
    match obj.remove(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(format!("{ctx}.{key} must be a string")),
    }
}

fn take_opt_u16(obj: &mut Map<String, Value>, key: &str, ctx: &str) -> Result<Option<u16>, String> {
    match obj.remove(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => parse_u16(&v, &format!("{ctx}.{key}")).map(Some),
    }
}

fn take_string_vec(
    obj: &mut Map<String, Value>,
    key: &str,
    ctx: &str,
) -> Result<Vec<String>, String> {
    match obj.remove(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(arr)) => arr
            .into_iter()
            .enumerate()
            .map(|(i, v)| match v {
                Value::String(s) => Ok(s),
                _ => Err(format!("{ctx}.{key}[{i}] must be a string")),
            })
            .collect(),
        Some(_) => Err(format!("{ctx}.{key} must be an array of strings")),
    }
}

fn take_piles_full(
    obj: &mut Map<String, Value>,
    key: &str,
    ctx: &str,
) -> Result<Option<(String, Vec<u16>)>, String> {
    let Some(val) = obj.remove(key) else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let map = val
        .as_object()
        .ok_or_else(|| format!("{ctx}.{key} must be an object"))?;
    let group = map
        .get("group")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{ctx}.{key}.group must be a string"))?
        .to_string();
    let piles = opt_u16_vec(map.get("piles"), &format!("{ctx}.{key}.piles"))?.unwrap_or_default();
    Ok(Some((group, piles)))
}

fn take_group_count_pair(
    obj: &mut Map<String, Value>,
    key: &str,
    ctx: &str,
) -> Result<Option<(String, u16)>, String> {
    let Some(val) = obj.remove(key) else {
        return Ok(None);
    };
    peek_group_count_pair(Some(&val), &format!("{ctx}.{key}"))
}

fn peek_group_count_pair(val: Option<&Value>, path: &str) -> Result<Option<(String, u16)>, String> {
    let Some(val) = val else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let arr = val
        .as_array()
        .filter(|a| a.len() == 2)
        .ok_or_else(|| format!("{path} must be a 2-element array [group, count]"))?;
    let group = arr[0]
        .as_str()
        .ok_or_else(|| format!("{path}[0] must be a string"))?
        .to_string();
    let count = parse_u16(&arr[1], &format!("{path}[1]"))?;
    Ok(Some((group, count)))
}

fn opt_u16_vec(val: Option<&Value>, path: &str) -> Result<Option<Vec<u16>>, String> {
    let Some(val) = val else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let arr = val
        .as_array()
        .ok_or_else(|| format!("{path} must be an array of integers"))?;
    arr.iter()
        .enumerate()
        .map(|(i, v)| parse_u16(v, &format!("{path}[{i}]")))
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn opt_u16_matrix(val: Option<&Value>, path: &str) -> Result<Vec<Vec<u16>>, String> {
    let Some(val) = val else {
        return Ok(Vec::new());
    };
    if val.is_null() {
        return Ok(Vec::new());
    }
    let arr = val
        .as_array()
        .ok_or_else(|| format!("{path} must be an array of integer arrays"))?;
    arr.iter()
        .enumerate()
        .map(|(i, v)| {
            opt_u16_vec(Some(v), &format!("{path}[{i}]"))
                .and_then(|opt| opt.ok_or_else(|| format!("{path}[{i}] must be an array")))
        })
        .collect()
}

fn parse_u16(val: &Value, path: &str) -> Result<u16, String> {
    let n = val
        .as_u64()
        .ok_or_else(|| format!("{path} must be a non-negative integer"))?;
    u16::try_from(n).map_err(|_| format!("{path} exceeds u16 range: {n}"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::rules::Rules;

    #[test]
    fn migrates_single_group_and_stock_fields_and_parses_as_v2_rules() {
        let v1 = json!({
            "name": "Spider Test",
            "groups": [
                {"name": "stock", "kind": "stock"},
                {"name": "waste", "kind": "waste"},
                {
                    "name": "foundation",
                    "kind": "foundation",
                    "count": 4,
                    "accept_when_stock_empty": true
                },
                {
                    "name": "tableau",
                    "kind": "tableau",
                    "count": 10,
                    "compact": true,
                    "compact_when_stock_empty": true,
                    "refill_when_stock_at_most": 3,
                    "moves_when_any_empty": "waste",
                    "flip_when_all_at_most": 2
                }
            ],
            "stock": {
                "to": "tableau",
                "require_no_empty": true
            }
        });

        let v2 = migrate_v1_json(&v1).expect("migration should succeed");
        let parsed =
            Rules::from_json(&v2.to_string()).expect("migrated JSON must parse as v2 Rules");

        assert_eq!(
            parsed.groups[2].can_accept_if,
            Some(Cond::Empty(Target::Stock))
        );
        assert_eq!(
            parsed.groups[3].compact_if,
            Some(Cond::Empty(Target::Stock))
        );
        assert_eq!(
            parsed.groups[3].refill_if,
            Some(Cond::StockCards { cmp: Cmp::Le, n: 3 })
        );
        assert_eq!(
            parsed.groups[3].can_leave_if,
            Some(Cond::Empty(Target::AnyIn("waste".into())))
        );
        assert_eq!(
            parsed.groups[3].flip_if,
            Some(Cond::MaxPileLen {
                group: "tableau".into(),
                cmp: Cmp::Le,
                n: 2,
            })
        );
        assert_eq!(
            parsed.stock.as_ref().unwrap().can_deal_if,
            Some(Cond::NonEmpty(Target::AllIn("tableau".into())))
        );

        // Idempotent on already-migrated JSON.
        let v2_again = migrate_v1_json(&v2).expect("re-migration should succeed");
        assert_eq!(v2_again, v2);
    }

    #[test]
    fn migrates_combined_hooks_into_all_and_removes_false_fields() {
        let v1 = json!({
            "name": "Combined",
            "groups": [
                {"name": "stock", "kind": "stock"},
                {"name": "waste", "kind": "waste"},
                {"name": "reserve", "kind": "reserve", "count": 4},
                {"name": "foundation", "kind": "foundation", "count": 4},
                {
                    "name": "tableau",
                    "kind": "tableau",
                    "count": 4,
                    "accept_when_stock_empty": true,
                    "accept_when_waste_empty": true,
                    "accept_only_when_empty": true,
                    "accept_first_round_only": true,
                    "accept_when_same_index_empty": "reserve",
                    "accept_when_piles_full": {"group": "foundation", "piles": [0, 2]},
                    "requires_same_index_non_empty": "reserve",
                    "requires_same_index_groups_non_empty": ["foundation"],
                    "min_accept_len": 1,
                    "from_requires_left_empty": true,
                    "empty_needs_group_empty": "reserve",
                    "empty_requires_same_index_non_empty": "foundation",
                    "requires_prev_non_empty": true,
                    "empty_needs_first_full": true,
                    "moves_when_stock_empty": true,
                    "moves_when_slice_empty": "reserve",
                    "moves_when_group_cards_at_least": ["foundation", 6],
                    "flip_when_any_empty": "reserve",
                    "flip_when_same_index_full": "foundation",
                    "flip_when_same_index_non_empty": "reserve",
                    "flip_after_prev_empty": true,
                    "flip_when_dealt_out": true,
                    "refill_when_empty": "reserve",
                    "compact_when_stock_empty": false
                }
            ],
            "stock": {
                "to": "waste",
                "only_when_empty": true,
                "require_no_empty_group": "tableau",
                "require_group_empty": "reserve",
                "only_when_empty_first_round": false
            }
        });

        let v2 = migrate_v1_json(&v1).expect("migration should succeed");
        let tab = &v2["groups"][4];
        assert!(tab.get("compact_when_stock_empty").is_none());
        assert!(tab.get("accept_when_stock_empty").is_none());

        let parsed = Rules::from_json(&v2.to_string()).expect("must parse as v2 Rules");
        let t = &parsed.groups[4];
        assert_eq!(
            t.can_accept_if,
            Some(Cond::All(vec![
                Cond::Empty(Target::Stock),
                Cond::Empty(Target::Waste),
                Cond::Empty(Target::SelfPile),
                Cond::Round { cmp: Cmp::Eq, n: 0 },
                Cond::Any(vec![
                    Cond::From(Target::SameIndex("reserve".into())),
                    Cond::Empty(Target::SameIndex("reserve".into())),
                ]),
                Cond::Full(Target::Pile {
                    group: "foundation".into(),
                    pile: 0,
                }),
                Cond::Full(Target::Pile {
                    group: "foundation".into(),
                    pile: 2,
                }),
                Cond::NonEmpty(Target::SameIndex("reserve".into())),
                Cond::NonEmpty(Target::SameIndex("foundation".into())),
                Cond::CardCount {
                    target: Target::SelfPile,
                    cmp: Cmp::Ge,
                    n: 1,
                },
                Cond::Empty(Target::SourceLeft),
            ]))
        );
        assert_eq!(
            t.can_empty_accept_if,
            Some(Cond::All(vec![
                Cond::Any(vec![
                    Cond::Not(Box::new(Cond::From(Target::Waste))),
                    Cond::Empty(Target::AllIn("reserve".into())),
                ]),
                Cond::NonEmpty(Target::SameIndex("foundation".into())),
                Cond::Any(vec![
                    Cond::PileIndex { cmp: Cmp::Eq, n: 0 },
                    Cond::NonEmpty(Target::PrevPile),
                ]),
                Cond::Full(Target::Pile {
                    group: "tableau".into(),
                    pile: 0,
                }),
            ]))
        );
        assert_eq!(
            t.can_leave_if,
            Some(Cond::All(vec![
                Cond::Empty(Target::Stock),
                Cond::Empty(Target::Slice("reserve".into())),
                Cond::CardCount {
                    target: Target::Group("foundation".into()),
                    cmp: Cmp::Ge,
                    n: 6,
                },
            ]))
        );
        assert_eq!(
            t.flip_if,
            Some(Cond::All(vec![
                Cond::Empty(Target::AnyIn("reserve".into())),
                Cond::Full(Target::SameIndex("foundation".into())),
                Cond::NonEmpty(Target::SameIndex("reserve".into())),
                Cond::Any(vec![
                    Cond::PileIndex { cmp: Cmp::Eq, n: 0 },
                    Cond::Empty(Target::PrevPile),
                ]),
                Cond::Empty(Target::Stock),
                Cond::Empty(Target::Waste),
            ]))
        );
        assert_eq!(
            t.refill_if,
            Some(Cond::Empty(Target::AllIn("reserve".into())))
        );
        assert_eq!(t.compact_if, None);
        assert_eq!(
            parsed.stock.as_ref().unwrap().can_deal_if,
            Some(Cond::All(vec![
                Cond::NonEmpty(Target::AllIn("tableau".into())),
                Cond::Empty(Target::AllIn("reserve".into())),
                Cond::Empty(Target::AllIn("waste".into())),
            ]))
        );
    }

    #[test]
    fn migrates_stock_require_no_empty_with_final_to_and_piles() {
        let v1 = json!({
            "name": "FinalTo",
            "groups": [
                {"name": "stock", "kind": "stock"},
                {"name": "reserve", "kind": "reserve", "count": 2},
                {"name": "tableau", "kind": "tableau", "count": 4}
            ],
            "stock": {
                "to": "tableau",
                "piles": [0, 1, 2],
                "final_to": "reserve",
                "require_no_empty": true
            }
        });

        let v2 = migrate_v1_json(&v1).expect("migration should succeed");
        let parsed = Rules::from_json(&v2.to_string()).expect("must parse as v2 Rules");
        assert_eq!(
            parsed.stock.unwrap().can_deal_if,
            Some(Cond::Any(vec![
                Cond::StockCards { cmp: Cmp::Le, n: 2 },
                Cond::All(vec![
                    Cond::NonEmpty(Target::Pile {
                        group: "tableau".into(),
                        pile: 0,
                    }),
                    Cond::NonEmpty(Target::Pile {
                        group: "tableau".into(),
                        pile: 1,
                    }),
                    Cond::NonEmpty(Target::Pile {
                        group: "tableau".into(),
                        pile: 2,
                    }),
                ]),
            ]))
        );
    }

    #[test]
    fn migrates_only_when_empty_first_round_and_piles_full_all() {
        let v1 = json!({
            "name": "FirstRoundStock",
            "groups": [
                {"name": "stock", "kind": "stock"},
                {"name": "foundation", "kind": "foundation", "count": 4},
                {
                    "name": "jokers",
                    "kind": "foundation",
                    "accept_when_piles_full": {"group": "foundation"}
                },
                {"name": "tableau", "kind": "tableau", "count": 3}
            ],
            "stock": {
                "to": "tableau",
                "only_when_empty_first_round": true
            }
        });

        let v2 = migrate_v1_json(&v1).expect("migration should succeed");
        let parsed = Rules::from_json(&v2.to_string()).expect("must parse as v2 Rules");
        assert_eq!(
            parsed.groups[2].can_accept_if,
            Some(Cond::Full(Target::AllIn("foundation".into())))
        );
        assert_eq!(
            parsed.stock.unwrap().can_deal_if,
            Some(Cond::Any(vec![
                Cond::Round { cmp: Cmp::Ne, n: 0 },
                Cond::Empty(Target::AllIn("tableau".into())),
            ]))
        );
    }
}
