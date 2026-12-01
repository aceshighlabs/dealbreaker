//! Compilation of stock, redeal, and talon-compression rules.

use crate::card::FACES;
use crate::rules::*;

use super::super::ir::{compile_cond, DealCheck, EffectFlags, SettleEffect};
use super::super::{
    err_at, CompiledBonusRedeals, Group, PileRules, Redeal, Removal, RulesError, RulesErrorKind,
    Stock,
};
use super::{find_group, resolve_group_piles, validate_rank, MAX_PILES};

pub(super) fn add_hidden_scratch(
    name: &str,
    path: &str,
    groups: &mut Vec<Group>,
    pile_group: &mut Vec<u16>,
    pile_rules: &mut Vec<PileRules>,
    start: &mut u16,
) -> Result<u16, RulesError> {
    groups.push(Group::hidden_scratch(name, *start));
    pile_rules.push(PileRules {
        build: Build::default(),
        empty: EmptyRule::None,
        moves: MoveUnit::None,
        max_cards: u16::MAX,
        min_cards: 0,
        max_accept: 0,
        empty_max_accept: 0,
        non_empty_max_accept: 0,
        complete_runs: false,
        autoplay: false,
        competing_foundation: false,
        sink: false,
        admits: 0,
        empty_suit: None,
        fits: [0; FACES],
        wild: false,
        wild_permissive: false,
        joker_anywhere: false,
        min_accept: 0,
        after_pile: None,
        after_pile_bottom: None,
    });
    pile_group.push(groups.len() as u16 - 1);
    *start = start
        .checked_add(1)
        .filter(|&n| n <= MAX_PILES)
        .ok_or_else(|| {
            RulesError::at(
                path,
                RulesErrorKind::CapacityExceeded,
                format!("too many piles (at most {MAX_PILES})"),
            )
        })?;
    Ok(*start - 1)
}

pub(super) fn compile_redeal(
    rules: &Rules,
    groups: &mut Vec<Group>,
    pile_group: &mut Vec<u16>,
    pile_rules: &mut Vec<PileRules>,
    start: &mut u16,
) -> Result<Option<Redeal>, RulesError> {
    let Some(rd) = &rules.redeal else {
        return Ok(None);
    };
    if rules.stock.is_some() {
        return err_at(
            "/redeal",
            RulesErrorKind::IncompatibleRules,
            "a game can't have both stock rules and a tableau redeal",
        );
    }
    let gi = find_group(rules, &rd.group, "/redeal/group")?;
    if groups[gi as usize].symmetric && groups[gi as usize].count > 1 {
        groups[gi as usize].symmetric_when_no_redeal = true;
    }
    groups[gi as usize].symmetric = false;
    if matches!(
        rd.how,
        RedealHow::GridShuffle
            | RedealHow::GridShuffleRandomGaps
            | RedealHow::GridShuffleEndGaps
            | RedealHow::CompactColumns { .. }
    ) && groups[gi as usize].columns.is_none()
    {
        return err_at(
            "/redeal/how",
            RulesErrorKind::IncompatibleRules,
            "grid redeals need a grid layout",
        );
    }
    let refill = match &rd.how {
        RedealHow::Compact {
            refill_from: Some(n),
        } => Some((n, "/redeal/how/compact/refill_from")),
        RedealHow::CompactColumns {
            refill_from: Some(n),
        } => Some((n, "/redeal/how/compact_columns/refill_from")),
        RedealHow::FillEmpty { refill_from: n } => Some((n, "/redeal/how/fill_empty/refill_from")),
        RedealHow::ShuffleFill { reserve: n, .. } => Some((n, "/redeal/how/shuffle_fill/reserve")),
        _ => None,
    }
    .map(|(n, path)| {
        let rf = find_group(rules, n, path)?;
        if groups[rf as usize].count > 1 {
            groups[rf as usize].symmetric = false;
            groups[rf as usize].symmetric_when_no_stock = false;
            groups[rf as usize].symmetric_when_no_redeal = false;
        }
        Ok(rf)
    })
    .transpose()?;
    let zero_per_pile_path = match rd.how {
        RedealHow::Regroup { per_pile: 0 } => Some("/redeal/how/regroup/per_pile"),
        RedealHow::Shuffle { per_pile: 0 } => Some("/redeal/how/shuffle/per_pile"),
        RedealHow::ShuffleFill { per_pile: 0, .. } => Some("/redeal/how/shuffle_fill/per_pile"),
        RedealHow::ShuffleTopUp { per_pile: 0 } => Some("/redeal/how/shuffle_top_up/per_pile"),
        _ => None,
    };
    if let Some(path) = zero_per_pile_path {
        return err_at(
            path,
            RulesErrorKind::InvalidCount,
            "redeal per_pile must be at least 1",
        );
    }
    // A redeal gathers cards on a hidden scratch pile.
    let gather = add_hidden_scratch("__gather", "/redeal", groups, pile_group, pile_rules, start)?;
    Ok(Some(Redeal {
        group: gi,
        times: if rd.unlimited { u32::MAX } else { rd.times },
        how: rd.how.clone(),
        gather,
        refill,
    }))
}

pub(super) fn compile_stock(
    rules: &Rules,
    groups: &mut [Group],
    sweep_scratch: Option<u16>,
) -> Result<(Option<Stock>, Option<u16>), RulesError> {
    let stock_groups: Vec<usize> = groups
        .iter()
        .enumerate()
        .filter(|(_, g)| g.kind == PileKind::Stock)
        .map(|(i, _)| i)
        .collect();
    if stock_groups.len() > 1 {
        return err_at(
            format!("/groups/{}/kind", stock_groups[1]),
            RulesErrorKind::IncompatibleRules,
            "at most one stock group",
        );
    }
    let stock_pile = stock_groups.first().map(|&sg| groups[sg].start);
    let stock = match (&rules.stock, stock_groups.first()) {
        (Some(sr), Some(&sg)) => {
            let target = find_group(rules, &sr.to, "/stock/to")?;
            let tk = groups[target as usize].kind;
            if matches!(tk, PileKind::Stock) {
                return err_at(
                    "/stock/to",
                    RulesErrorKind::IncompatibleRules,
                    "the stock can't deal to itself",
                );
            }
            if sr.count == 0 {
                return err_at(
                    "/stock/count",
                    RulesErrorKind::InvalidCount,
                    "stock count must be at least 1",
                );
            }
            if let Some(r) = sr.open_next_on_rank {
                validate_rank("/stock/open_next_on_rank", "stock open_next_on_rank", r)?;
            }
            if let Some((ci, _)) = sr
                .count_per_round
                .iter()
                .enumerate()
                .find(|&(_, &c)| c == 0)
            {
                return err_at(
                    format!("/stock/count_per_round/{ci}"),
                    RulesErrorKind::InvalidCount,
                    "stock count_per_round entries must be at least 1",
                );
            }
            let final_to = match &sr.final_to {
                None => None,
                Some(name) => {
                    let ft = find_group(rules, name, "/stock/final_to")?;
                    let ftk = groups[ft as usize].kind;
                    if matches!(ftk, PileKind::Stock) {
                        return err_at(
                            "/stock/final_to",
                            RulesErrorKind::IncompatibleRules,
                            "stock final_to can't be the stock",
                        );
                    }
                    if ftk != PileKind::Waste && ftk != PileKind::Foundation {
                        if groups[ft as usize].symmetric && groups[ft as usize].count > 1 {
                            groups[ft as usize].symmetric_when_no_stock = true;
                        }
                        groups[ft as usize].symmetric = false;
                    }
                    Some(ft)
                }
            };
            let targets = match &sr.piles {
                None => groups[target as usize].piles().collect(),
                Some(ix) => resolve_group_piles(
                    &groups[target as usize],
                    ix,
                    "stock piles",
                    "/stock/piles",
                )?,
            };
            let piles_per_round = sr
                .piles_per_round
                .iter()
                .enumerate()
                .map(|(ri, ix)| {
                    resolve_group_piles(
                        &groups[target as usize],
                        ix,
                        "stock piles_per_round",
                        &format!("/stock/piles_per_round/{ri}"),
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            let final_piles = match &sr.final_piles {
                None => None,
                Some(ix) => Some(resolve_group_piles(
                    &groups[target as usize],
                    ix,
                    "stock final_piles",
                    "/stock/final_piles",
                )?),
            };
            let final_split_to = match &sr.final_split_to {
                None => None,
                Some(name) => {
                    let ft = find_group(rules, name, "/stock/final_split_to")?;
                    if matches!(groups[ft as usize].kind, PileKind::Stock) {
                        return err_at(
                            "/stock/final_split_to",
                            RulesErrorKind::IncompatibleRules,
                            "stock final_split_to can't be the stock",
                        );
                    }
                    Some(groups[ft as usize].start)
                }
            };
            let auto_for_empty = match &sr.auto_for_empty {
                None => None,
                Some(name) => Some(find_group(rules, name, "/stock/auto_for_empty")?),
            };
            if sr.skip_empty && sr.first_empty {
                return err_at(
                    "/stock/skip_empty",
                    RulesErrorKind::IncompatibleRules,
                    "stock skip_empty can't be combined with first_empty",
                );
            }
            if sr.fill_grid_holes_then_row && groups[target as usize].columns.is_none() {
                return err_at(
                    "/stock/fill_grid_holes_then_row",
                    RulesErrorKind::IncompatibleRules,
                    "stock fill_grid_holes_then_row needs a grid target group",
                );
            }
            if sr.fill_grid_holes_repeat && !sr.fill_grid_holes_then_row {
                return err_at(
                    "/stock/fill_grid_holes_repeat",
                    RulesErrorKind::IncompatibleRules,
                    "stock fill_grid_holes_repeat needs fill_grid_holes_then_row",
                );
            }
            if sr.redeal_redistribute_reverse && sr.unlimited_redeals {
                return err_at(
                    "/stock/redeal_redistribute_reverse",
                    RulesErrorKind::IncompatibleRules,
                    "stock redeal_redistribute_reverse requires finite redeals",
                );
            }
            let skip_when_same_index_full = match &sr.skip_when_same_index_full {
                None => None,
                Some(name) => {
                    let ogi = find_group(rules, name, "/stock/skip_when_same_index_full")?;
                    let tg_start = groups[target as usize].start;
                    let og_count = groups[ogi as usize].count;
                    if let Some(&p) = targets
                        .iter()
                        .chain(piles_per_round.iter().flatten())
                        .find(|&&p| (p - tg_start) >= og_count)
                    {
                        return err_at(
                            "/stock/skip_when_same_index_full",
                            RulesErrorKind::InvalidValue,
                            format!(
                                "stock skip_when_same_index_full group {name:?} has no pile {}",
                                p - tg_start
                            ),
                        );
                    }
                    Some(ogi)
                }
            };
            let drop_to_before_deal = match &sr.drop_to_before_deal {
                None => None,
                Some(name) => {
                    let ogi = find_group(rules, name, "/stock/drop_to_before_deal")?;
                    let tg_start = groups[target as usize].start;
                    let og_count = groups[ogi as usize].count;
                    if let Some(&p) = targets
                        .iter()
                        .chain(piles_per_round.iter().flatten())
                        .find(|&&p| (p - tg_start) >= og_count)
                    {
                        return err_at(
                            "/stock/drop_to_before_deal",
                            RulesErrorKind::InvalidValue,
                            format!(
                                "stock drop_to_before_deal group {name:?} has no pile {}",
                                p - tg_start
                            ),
                        );
                    }
                    Some(ogi)
                }
            };
            let mut redeal_from_groups = Vec::with_capacity(sr.redeal_from_groups.len());
            for (ri, name) in sr.redeal_from_groups.iter().enumerate() {
                let path = format!("/stock/redeal_from_groups/{ri}");
                let gi = find_group(rules, name, &path)?;
                if groups[gi as usize].kind == PileKind::Stock {
                    return err_at(
                        path,
                        RulesErrorKind::IncompatibleRules,
                        "stock redeal_from_groups can't include the stock",
                    );
                }
                if groups[gi as usize].kind == PileKind::Foundation {
                    return err_at(
                        path,
                        RulesErrorKind::IncompatibleRules,
                        "stock redeal_from_groups can't include a foundation",
                    );
                }
                groups[gi as usize].symmetric = false;
                groups[gi as usize].symmetric_when_no_stock = false;
                groups[gi as usize].symmetric_when_no_redeal = false;
                redeal_from_groups.push(gi);
            }
            if sr.redeal_waste_onto_group
                && (redeal_from_groups.is_empty() || tk != PileKind::Waste)
            {
                return err_at(
                    "/stock/redeal_waste_onto_group",
                    RulesErrorKind::IncompatibleRules,
                    "stock redeal_waste_onto_group needs a waste target and redeal_from_groups",
                );
            }
            let redeal_bottom_count_from = match &sr.redeal_bottom_count_from {
                None => None,
                Some(name) => {
                    if tk != PileKind::Waste {
                        return err_at(
                            "/stock/redeal_bottom_count_from",
                            RulesErrorKind::IncompatibleRules,
                            "stock redeal_bottom_count_from needs a waste target",
                        );
                    }
                    let gi = find_group(rules, name, "/stock/redeal_bottom_count_from")?;
                    if matches!(groups[gi as usize].kind, PileKind::Stock | PileKind::Waste) {
                        return err_at(
                            "/stock/redeal_bottom_count_from",
                            RulesErrorKind::IncompatibleRules,
                            "stock redeal_bottom_count_from can't be a stock or waste",
                        );
                    }
                    Some(gi)
                }
            };
            let bookend = match &sr.bookend {
                None => None,
                Some(name) => {
                    let gi = find_group(rules, name, "/stock/bookend")?;
                    let bg = &groups[gi as usize];
                    if bg.kind == PileKind::Stock || bg.kind == PileKind::Foundation {
                        return err_at(
                            "/stock/bookend",
                            RulesErrorKind::IncompatibleRules,
                            "stock bookend can't be a stock or foundation group",
                        );
                    }
                    if matches!(tk, PileKind::Waste | PileKind::Foundation) {
                        return err_at(
                            "/stock/bookend",
                            RulesErrorKind::IncompatibleRules,
                            "stock bookend needs a multi-pile target",
                        );
                    }
                    groups[gi as usize].symmetric = false;
                    groups[gi as usize].symmetric_when_no_stock = false;
                    groups[gi as usize].symmetric_when_no_redeal = false;
                    Some(gi)
                }
            };
            let top_up_group_to = match &sr.top_up_group_to {
                None => None,
                Some((name, n)) => {
                    let gi = find_group(rules, name, "/stock/top_up_group_to/0")?;
                    if groups[gi as usize].kind == PileKind::Stock {
                        return err_at(
                            "/stock/top_up_group_to/0",
                            RulesErrorKind::IncompatibleRules,
                            "stock top_up_group_to can't be the stock",
                        );
                    }
                    groups[gi as usize].symmetric = false;
                    groups[gi as usize].symmetric_when_no_stock = false;
                    groups[gi as usize].symmetric_when_no_redeal = false;
                    Some((gi, *n))
                }
            };
            let redeal_switch_to_auto_refill = match &sr.redeal_switch_to_auto_refill {
                None => None,
                Some(name) => {
                    let gi = find_group(rules, name, "/stock/redeal_switch_to_auto_refill")?;
                    if groups[gi as usize].kind == PileKind::Stock {
                        return err_at(
                            "/stock/redeal_switch_to_auto_refill",
                            RulesErrorKind::IncompatibleRules,
                            "stock redeal_switch_to_auto_refill can't be the stock",
                        );
                    }
                    groups[gi as usize].symmetric = false;
                    groups[gi as usize].symmetric_when_no_stock = false;
                    groups[gi as usize].symmetric_when_no_redeal = false;
                    Some(gi)
                }
            };
            let sweep_to_discard_round1 = match &sr.sweep_to_discard_round1 {
                None => None,
                Some(name) => {
                    let gi = find_group(rules, name, "/stock/sweep_to_discard_round1")?;
                    if groups[gi as usize].kind == PileKind::Stock {
                        return err_at(
                            "/stock/sweep_to_discard_round1",
                            RulesErrorKind::IncompatibleRules,
                            "stock sweep_to_discard_round1 can't be the stock",
                        );
                    }
                    if gi == target {
                        return err_at(
                            "/stock/sweep_to_discard_round1",
                            RulesErrorKind::IncompatibleRules,
                            "stock sweep_to_discard_round1 discard can't be the target group",
                        );
                    }
                    if groups[gi as usize].count != 1 {
                        return err_at(
                            "/stock/sweep_to_discard_round1",
                            RulesErrorKind::InvalidCount,
                            "stock sweep_to_discard_round1 requires a single-pile discard group",
                        );
                    }
                    groups[gi as usize].symmetric = false;
                    groups[gi as usize].symmetric_when_no_stock = false;
                    groups[gi as usize].symmetric_when_no_redeal = false;
                    Some(gi)
                }
            };
            let sweep_group_on_waste = match &sr.sweep_group_on_waste {
                None => None,
                Some(name) => {
                    if tk != PileKind::Waste {
                        return err_at(
                            "/stock/sweep_group_on_waste",
                            RulesErrorKind::IncompatibleRules,
                            "stock sweep_group_on_waste requires stock target to be waste",
                        );
                    }
                    let gi = find_group(rules, name, "/stock/sweep_group_on_waste")?;
                    if groups[gi as usize].kind == PileKind::Stock || gi == target {
                        return err_at(
                            "/stock/sweep_group_on_waste",
                            RulesErrorKind::IncompatibleRules,
                            "stock sweep_group_on_waste can't be the stock or waste",
                        );
                    }
                    groups[gi as usize].symmetric = false;
                    groups[gi as usize].symmetric_when_no_stock = false;
                    groups[gi as usize].symmetric_when_no_redeal = false;
                    Some(gi)
                }
            };
            // A group that receives one card per pile from the stock isn't symmetric while the
            // stock can still deal: which pile gets which card depends on its position. Once the
            // stock is empty (and cannot redeal), the group becomes symmetric unless a positional
            // stock rule keeps it asymmetric.
            if tk != PileKind::Waste && tk != PileKind::Foundation {
                if sweep_to_discard_round1.is_some() {
                    groups[target as usize].symmetric = false;
                    groups[target as usize].symmetric_when_no_stock = false;
                    groups[target as usize].symmetric_when_no_redeal = false;
                } else {
                    if groups[target as usize].symmetric && groups[target as usize].count > 1 {
                        groups[target as usize].symmetric_when_no_stock = true;
                    }
                    groups[target as usize].symmetric = false;
                }
                if sweep_to_discard_round1.is_some() {
                    groups[target as usize].symmetric = false;
                    groups[target as usize].symmetric_when_no_stock = false;
                    groups[target as usize].symmetric_when_no_redeal = false;
                } else {
                    if !sr.redeal_redistribute_reverse
                        && skip_when_same_index_full.is_none()
                        && drop_to_before_deal.is_none()
                        && groups[target as usize].symmetric
                        && groups[target as usize].count > 1
                    {
                        groups[target as usize].symmetric_when_no_stock = true;
                    }
                    groups[target as usize].symmetric = false;
                    if sr.redeal_redistribute_reverse
                        || skip_when_same_index_full.is_some()
                        || drop_to_before_deal.is_some()
                    {
                        groups[target as usize].symmetric_when_no_stock = false;
                        groups[target as usize].symmetric_when_no_redeal = false;
                    }
                }
            }
            if let Some(ogi) = skip_when_same_index_full {
                groups[ogi as usize].symmetric = false;
                groups[ogi as usize].symmetric_when_no_stock = false;
                groups[ogi as usize].symmetric_when_no_redeal = false;
            }
            if let Some(ogi) = drop_to_before_deal {
                groups[ogi as usize].symmetric = false;
                groups[ogi as usize].symmetric_when_no_stock = false;
                groups[ogi as usize].symmetric_when_no_redeal = false;
            }
            if let Some(ft) = final_to {
                if groups[ft as usize].symmetric && groups[ft as usize].count > 1 {
                    groups[ft as usize].symmetric_when_no_stock = true;
                }
                groups[ft as usize].symmetric = false;
            }
            if sr.fill_empty_or_reshuffle {
                if matches!(tk, PileKind::Waste | PileKind::Foundation) {
                    return err_at(
                        "/stock/fill_empty_or_reshuffle",
                        RulesErrorKind::IncompatibleRules,
                        "fill_empty_or_reshuffle needs a multi-pile target",
                    );
                }
                let g = &mut groups[target as usize];
                if g.symmetric && g.count > 1 {
                    g.symmetric_when_no_stock = true;
                }
                g.symmetric = false;
            }
            if sr.reshuffle_at_counter.is_some() {
                if matches!(tk, PileKind::Waste | PileKind::Foundation) {
                    return err_at(
                        "/stock/reshuffle_at_counter",
                        RulesErrorKind::IncompatibleRules,
                        "reshuffle_at_counter needs a multi-pile target",
                    );
                }
                if rules.aux.is_none() {
                    return err_at(
                        "/stock/reshuffle_at_counter",
                        RulesErrorKind::IncompatibleRules,
                        "reshuffle_at_counter needs aux counters",
                    );
                }
                let g = &mut groups[target as usize];
                if g.symmetric && g.count > 1 {
                    g.symmetric_when_no_stock = true;
                }
                g.symmetric = false;
            }
            let fan_rows = match &sr.fan_rows {
                None => None,
                Some(name) => {
                    if rules.aux.is_none() || rules.pack.jokers > 0 {
                        return err_at(
                            "/stock/fan_rows",
                            RulesErrorKind::IncompatibleRules,
                            "stock fan_rows needs aux counters and no jokers",
                        );
                    }
                    if matches!(tk, PileKind::Waste | PileKind::Foundation) {
                        return err_at(
                            "/stock/fan_rows",
                            RulesErrorKind::IncompatibleRules,
                            "stock fan_rows needs a multi-pile target",
                        );
                    }
                    let gi = find_group(rules, name, "/stock/fan_rows")?;
                    if gi == target || matches!(groups[gi as usize].kind, PileKind::Stock) {
                        return err_at(
                            "/stock/fan_rows",
                            RulesErrorKind::IncompatibleRules,
                            "stock fan_rows can't be the stock or the target group",
                        );
                    }
                    let gr = &groups[gi as usize];
                    let top = rules.pack.ranks.iter().copied().max().unwrap_or(0);
                    if gr.count < u16::from(top) || groups[target as usize].count < 2 {
                        return err_at(
                            "/stock/fan_rows",
                            RulesErrorKind::InvalidCount,
                            "stock fan_rows needs a pile per rank and two fan slots",
                        );
                    }
                    if sr.redeals > 0
                        && !rules
                            .deal
                            .iter()
                            .any(|d| d.to == *name && d.set_aside.is_some() && d.count.is_some())
                    {
                        return err_at(
                            "/stock/fan_rows",
                            RulesErrorKind::IncompatibleRules,
                            "stock fan_rows redeals need a set_aside deal step to the group",
                        );
                    }
                    for g in [gi, target] {
                        let g = &mut groups[g as usize];
                        g.symmetric = false;
                        g.symmetric_when_no_stock = false;
                        g.symmetric_when_no_redeal = false;
                    }
                    Some(gi)
                }
            };
            if sr.wrap_mid_deal && tk != PileKind::Waste {
                return err_at(
                    "/stock/wrap_mid_deal",
                    RulesErrorKind::IncompatibleRules,
                    "stock wrap_mid_deal requires a waste target",
                );
            }
            let bonus_redeals = match &sr.bonus_redeals {
                None => None,
                Some(br) => {
                    if br.groups.is_empty() {
                        return err_at(
                            "/stock/bonus_redeals/groups",
                            RulesErrorKind::InvalidCount,
                            "stock bonus_redeals needs at least one group",
                        );
                    }
                    if br.threshold == 0 {
                        return err_at(
                            "/stock/bonus_redeals/threshold",
                            RulesErrorKind::InvalidCount,
                            "stock bonus_redeals threshold must be at least 1",
                        );
                    }
                    let mut gs = Vec::with_capacity(br.groups.len());
                    let mut count = None;
                    for (bi, name) in br.groups.iter().enumerate() {
                        let path = format!("/stock/bonus_redeals/groups/{bi}");
                        let gi = find_group(rules, name, &path)?;
                        let c = groups[gi as usize].count;
                        if c == 0 || c % 2 != 0 {
                            return err_at(
                                path,
                                RulesErrorKind::InvalidCount,
                                format!(
                                    "stock bonus_redeals group {name:?} must have an even non-zero pile count"
                                ),
                            );
                        }
                        if let Some(prev) = count {
                            if c != prev {
                                return err_at(
                                    path,
                                    RulesErrorKind::IncompatibleRules,
                                    "stock bonus_redeals groups must have the same pile count",
                                );
                            }
                        } else {
                            count = Some(c);
                        }
                        groups[gi as usize].symmetric = false;
                        groups[gi as usize].symmetric_when_no_stock = false;
                        groups[gi as usize].symmetric_when_no_redeal = false;
                        gs.push(gi);
                    }
                    Some(CompiledBonusRedeals {
                        groups: gs,
                        threshold: br.threshold,
                        max_redeals: br.max_redeals,
                    })
                }
            };
            let waste_group = groups
                .iter()
                .position(|g| g.kind == PileKind::Waste)
                .map(|i| i as u16);
            let waste_pile = waste_group.map(|gi| groups[gi as usize].start);
            let can_deal_cond = sr
                .can_deal_if
                .as_ref()
                .map(|c| {
                    compile_cond(
                        c,
                        rules,
                        groups,
                        sg as u16,
                        stock_pile,
                        waste_pile,
                        "/stock/can_deal_if",
                    )
                })
                .transpose()?;
            let redeals = if sr.unlimited_redeals {
                u32::MAX
            } else {
                sr.redeals
            };
            let deal_after_play_to = match &sr.deal_after_play_to {
                None => None,
                Some(n) => {
                    if tk != PileKind::Waste {
                        return err_at(
                            "/stock/deal_after_play_to",
                            RulesErrorKind::IncompatibleRules,
                            "stock deal_after_play_to requires a waste target",
                        );
                    }
                    Some(find_group(rules, n, "/stock/deal_after_play_to")?)
                }
            };
            let stock_effects = compute_stock_effects(
                sr,
                &can_deal_cond,
                sg as u16,
                target,
                tk,
                waste_group,
                stock_pile,
                waste_pile,
                redeals,
                skip_when_same_index_full.is_some(),
                drop_to_before_deal.is_some(),
                top_up_group_to.is_some(),
                sweep_to_discard_round1.is_some(),
                sweep_group_on_waste.is_some(),
                bookend.is_some(),
                !redeal_from_groups.is_empty(),
                fan_rows.is_some(),
                bonus_redeals.is_some(),
                auto_for_empty.is_some(),
                redeal_switch_to_auto_refill.is_some(),
                redeal_bottom_count_from.is_some(),
            );
            let target_count = groups[target as usize].count;
            let only_when_target_empty = can_deal_cond.as_ref().is_some_and(|c| {
                c.is_only_target_empty(target, target_count, tk == PileKind::Waste)
            });
            let s = Stock {
                pile: groups[sg].start,
                target,
                target_kind: tk,
                count: sr.count,
                count_per_round: sr.count_per_round.clone(),
                final_to,
                targets,
                piles_per_round,
                final_piles,
                redeals,
                auto: sr.auto,
                first_empty: sr.first_empty,
                skip_empty: sr.skip_empty,
                face_up: sr.face_up,
                deal_per_pile: sr.deal_per_pile,
                drop_to_before_deal,
                deal_down_then_up: sr.deal_down_then_up,
                redeal_reverse: sr.redeal_reverse,
                redeal_flip_stock: sr.redeal_flip_stock,
                redeal_gather_only: sr.redeal_gather_only,
                redeal_shuffle: sr.redeal_shuffle,
                redeal_deal_all_alternating: sr.redeal_deal_all_alternating,
                deal_empty_first: sr.deal_empty_first,
                divert_ranks: sr.divert_ranks.clone(),
                final_split_to,
                final_also_to: match &sr.final_also_to {
                    None => None,
                    Some(n) => Some(find_group(rules, n, "/stock/final_also_to")?),
                },
                auto_for_empty,
                skip_built_from: sr.skip_built_from,
                max_deals: sr.max_deals,
                skip_run_with_rank: sr.skip_run_with_rank,
                open_next_on_rank: sr.open_next_on_rank,
                fill_grid_holes_then_row: sr.fill_grid_holes_then_row,
                fill_grid_holes_repeat: sr.fill_grid_holes_repeat,
                redeal_redistribute_reverse: sr.redeal_redistribute_reverse,
                skip_when_same_index_full,
                redeal_from_groups,
                redeal_waste_onto_group: sr.redeal_waste_onto_group,
                bookend,
                top_up_group_to,
                redeal_switch_to_auto_refill,
                sweep_to_discard_round1,
                sweep_group_on_waste,
                sweep_scratch,
                fill_empty_or_reshuffle: sr.fill_empty_or_reshuffle,
                reshuffle_at_counter: sr.reshuffle_at_counter,
                fan_rows,
                wrap_mid_deal: sr.wrap_mid_deal,
                bonus_redeals,
                redeal_bottom_count_from,
                deal_after_play_to,
                can_deal_cond,
                only_when_target_empty,
                effects: stock_effects,
            };
            if s.redeals > 0 && s.target_kind == PileKind::Foundation {
                return err_at(
                    "/stock/redeals",
                    RulesErrorKind::IncompatibleRules,
                    "redeals can't gather from a foundation group",
                );
            }
            Some(s)
        }
        (None, _) => None,
        (Some(_), None) => {
            return err_at(
                "/stock",
                RulesErrorKind::IncompatibleRules,
                "stock rules given but no stock group",
            )
        }
    };
    Ok((stock, stock_pile))
}

#[allow(clippy::too_many_arguments)]
fn compute_stock_effects(
    sr: &StockRules,
    can_deal_cond: &Option<super::super::ir::CompiledCond>,
    stock_group: u16,
    target_group: u16,
    target_kind: PileKind,
    waste_group: Option<u16>,
    stock_pile: Option<u16>,
    waste_pile: Option<u16>,
    redeals: u32,
    has_skip_when_same_index_full: bool,
    has_drop_to_before_deal: bool,
    has_top_up_group_to: bool,
    has_sweep_to_discard_round1: bool,
    has_sweep_group_on_waste: bool,
    has_bookend: bool,
    has_redeal_from_groups: bool,
    has_fan_rows: bool,
    has_bonus_redeals: bool,
    has_auto_for_empty: bool,
    has_redeal_switch_to_auto_refill: bool,
    has_redeal_bottom_count_from: bool,
) -> EffectFlags {
    let mut effects = EffectFlags::EMPTY;
    if let Some(cond) = can_deal_cond.clone() {
        effects |= DealCheck::Cond {
            cond,
            stock_group,
            target_group,
            target_kind,
            waste_group,
            stock_pile,
            waste_pile,
        }
        .effects();
    }
    let flags: &[(bool, DealCheck)] = &[
        (sr.skip_empty, DealCheck::SkipEmpty),
        (sr.first_empty, DealCheck::FirstEmpty),
        (sr.deal_empty_first, DealCheck::DealEmptyFirst),
        (sr.skip_built_from.is_some(), DealCheck::SkipBuiltFrom),
        (sr.skip_run_with_rank.is_some(), DealCheck::SkipRunWithRank),
        (sr.max_deals.is_some(), DealCheck::MaxDeals),
        (sr.open_next_on_rank.is_some(), DealCheck::OpenNextOnRank),
        (
            sr.fill_grid_holes_then_row || sr.fill_grid_holes_repeat,
            DealCheck::FillGridHoles,
        ),
        (
            sr.redeal_redistribute_reverse,
            DealCheck::RedealRedistributeReverse,
        ),
        (
            has_skip_when_same_index_full,
            DealCheck::SkipWhenSameIndexFull,
        ),
        (has_drop_to_before_deal, DealCheck::DropToBeforeDeal),
        (has_top_up_group_to, DealCheck::TopUpGroupTo),
        (has_sweep_to_discard_round1, DealCheck::SweepToDiscardRound1),
        (has_sweep_group_on_waste, DealCheck::SweepGroupOnWaste),
        (has_bookend, DealCheck::Bookend),
        (has_redeal_from_groups, DealCheck::RedealFromGroups),
        (sr.fill_empty_or_reshuffle, DealCheck::FillEmptyOrReshuffle),
        (
            sr.reshuffle_at_counter.is_some(),
            DealCheck::ReshuffleAtCounter,
        ),
        (has_fan_rows, DealCheck::FanRows),
        (sr.wrap_mid_deal, DealCheck::WrapMidDeal),
        (has_bonus_redeals, DealCheck::BonusRedeals),
        (has_auto_for_empty, DealCheck::AutoForEmpty),
        (
            has_redeal_switch_to_auto_refill,
            DealCheck::RedealSwitchToAutoRefill,
        ),
        (
            has_redeal_bottom_count_from,
            DealCheck::RedealBottomCountFrom,
        ),
        (sr.face_up, DealCheck::FaceUp),
        (
            redeals > 0 && target_kind != PileKind::Waste,
            DealCheck::NonWasteRedeals,
        ),
    ];
    for (active, dc) in flags {
        if *active {
            effects |= dc.effects();
        }
    }
    if sr.auto {
        effects |= SettleEffect::StockAuto.effects();
    }
    effects
}

pub(super) fn can_compress_talon(
    stock: &Option<Stock>,
    waste: Option<u16>,
    groups: &[Group],
    pile_group: &[u16],
    pile_rules: &[PileRules],
    removal: &[Removal],
    effects: EffectFlags,
) -> bool {
    if effects.contains(EffectFlags::DISABLES_TALON_COMPRESS) {
        return false;
    }
    match (stock, waste) {
        (Some(s), Some(w)) if s.target_kind == PileKind::Waste => {
            let wg = &groups[s.target as usize];
            let sg = pile_group[s.pile as usize];
            debug_assert_eq!(w, wg.start);
            let feeds_refill = groups.iter().any(|g| {
                g.refill_from.contains(&s.target)
                    || g.refill_from.contains(&sg)
                    || g.refill_group_on_leave.is_some()
                    || g.refill_self_on_leave
                    || g.spill_when_hollow
            });
            let feeds_flush = wg.flush_at_len.is_some()
                || groups.iter().any(|g| {
                    g.flush_at_len
                        .as_ref()
                        .is_some_and(|f| f.pull_from == Some(s.target) || f.pull_from == Some(sg))
                });
            let stock_playable = pile_rules[s.pile as usize].moves != MoveUnit::None
                || removal.iter().any(|r| r.from & (1 << sg) != 0);
            !feeds_refill
                && !feeds_flush
                && !stock_playable
                && (pile_rules[w as usize].moves != MoveUnit::None
                    || removal.iter().any(|r| r.from & (1 << s.target) != 0))
        }
        _ => false,
    }
}
