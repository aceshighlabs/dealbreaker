//! Compilation of pile groups, per-pile overrides, and v2 IR hooks.

use crate::card::{Card, FACES, JOKER};
use crate::rules::*;

use super::super::ir::{
    compile_cond, DealCheck, EffectFlags, EmptyCheck, LeaveCheck, PlaceCheck, SettleEffect,
};
use super::super::{
    err_at, CompiledFlushAtLen, CompiledFromPileMap, CompiledLeaveRefill, CompiledPairFlush,
    CompiledSecondaryStock, CompiledStaging, CompiledTieredSet, Group, PileRules, RulesError,
    RulesErrorKind, Stock,
};
use super::{
    check_push_off_cycles, check_refill_cycles, find_group, resolve_group_mask, validate_rank,
    CompiledPack, MAX_PILES,
};

fn compile_pile_rules(
    rules: &Rules,
    gi: usize,
    g: &GroupRules,
    pile_index: u16,
    pack: &CompiledPack,
) -> Result<PileRules, RulesError> {
    // Later overrides win over earlier ones; any override wins over the group.
    let mut build = g.build.clone();
    let mut build_path = format!("/groups/{gi}/build");
    let mut empty = g.empty.clone();
    let mut empty_path = format!("/groups/{gi}/empty");
    let mut moves = g.moves;
    let mut max_cards = g.max_cards;
    let mut min_cards = g.min_cards;
    let mut max_accept = g.max_accept;
    let mut empty_max_accept = g.empty_max_accept;
    let mut non_empty_max_accept = g.non_empty_max_accept;
    let mut suit = g.suit;
    let mut empty_suit = g.empty_suit;
    let mut color = g.color;
    for (oi, o) in g.piles.iter().enumerate() {
        if !o.piles.contains(&pile_index) {
            continue;
        }
        if o.build.is_some() {
            build = o.build.clone();
            build_path = format!("/groups/{gi}/piles/{oi}/build");
        }
        if o.empty.is_some() {
            empty = o.empty.clone();
            empty_path = format!("/groups/{gi}/piles/{oi}/empty");
        }
        moves = o.moves.or(moves);
        max_cards = o.max_cards.or(max_cards);
        min_cards = o.min_cards.or(min_cards);
        max_accept = o.max_accept.or(max_accept);
        empty_max_accept = o.empty_max_accept.or(empty_max_accept);
        non_empty_max_accept = o.non_empty_max_accept.or(non_empty_max_accept);
        suit = o.suit.or(suit);
        empty_suit = o.empty_suit.or(empty_suit);
        color = o.color.or(color);
    }
    let build = build.unwrap_or_else(|| match g.kind {
        PileKind::Foundation => Build {
            by: BuildBy::Suit,
            dir: Dir::Up,
            ..Build::default()
        },
        _ => Build::default(),
    });
    if build.step == 0 || build.step >= pack.nranks.max(2) {
        return err_at(
            format!("{build_path}/step"),
            RulesErrorKind::InvalidValue,
            format!("{:?}: build step out of range", g.name),
        );
    }
    if let Some((si, _)) = build
        .suit_steps
        .iter()
        .enumerate()
        .find(|&(_, &(_, k))| k == 0 || k >= pack.nranks.max(2))
    {
        return err_at(
            format!("{build_path}/suit_steps/{si}"),
            RulesErrorKind::InvalidValue,
            format!("{:?}: build step out of range", g.name),
        );
    }
    if build.by == BuildBy::SuitChain && (build.dir != Dir::Up || build.suit_cycle.len() < 2) {
        return err_at(
            &build_path,
            RulesErrorKind::IncompatibleRules,
            format!(
                "{:?}: suit_chain needs dir up and a suit_cycle of at least two suits",
                g.name
            ),
        );
    }
    let empty = empty.unwrap_or(match g.kind {
        PileKind::Foundation => EmptyRule::Rank(if build.dir == Dir::Down {
            pack.last_rank
        } else {
            pack.first_rank
        }),
        PileKind::Tableau | PileKind::Cell => EmptyRule::Any,
        _ => EmptyRule::None,
    });
    match &empty {
        EmptyRule::Rank(r) => validate_rank(&format!("{empty_path}/rank"), &g.name, *r)?,
        EmptyRule::Ranks(rs) => {
            for (ri, &r) in rs.iter().enumerate() {
                validate_rank(&format!("{empty_path}/ranks/{ri}"), &g.name, r)?;
            }
        }
        EmptyRule::ExceptRanks(rs) => {
            for (ri, &r) in rs.iter().enumerate() {
                validate_rank(&format!("{empty_path}/except_ranks/{ri}"), &g.name, r)?;
            }
        }
        EmptyRule::AfterLeft { first } => {
            validate_rank(&format!("{empty_path}/after_left/first"), &g.name, *first)?;
        }
        EmptyRule::AfterNeighbor { first } if *first != 0 => {
            validate_rank(
                &format!("{empty_path}/after_neighbor/first"),
                &g.name,
                *first,
            )?;
        }
        _ => {}
    }
    let moves = moves.unwrap_or(match g.kind {
        PileKind::Foundation | PileKind::Stock => MoveUnit::None,
        _ => MoveUnit::Top,
    });
    let max_cards = max_cards.unwrap_or(match g.kind {
        PileKind::Cell => 1,
        _ if g.complete_runs => pack.nranks as u16,
        _ => u16::MAX,
    });
    let max_accept = max_accept.unwrap_or(match g.kind {
        PileKind::Foundation if g.complete_runs => pack.nranks as u16,
        PileKind::Foundation => 1,
        _ => u16::MAX,
    });
    let mut admits = 0u64;
    for f in 0..JOKER {
        let c = Card::from_face(f);
        if suit.is_none_or(|s| c.suit() == s)
            && color.is_none_or(|k| c.color() == k)
            && g.exclude_suit != Some(c.suit())
        {
            admits |= 1 << f;
        }
    }
    // A joker can stand for a card of any suit.
    admits |= 1 << JOKER;
    if g.joker_only {
        admits = 1 << JOKER;
    }
    if g.no_jokers {
        admits &= !(1 << JOKER);
    }
    let after_pile = match &empty {
        EmptyRule::AfterPile { group, offset } => {
            let ref_gi = find_group(rules, group, &format!("{empty_path}/after_pile/group"))?;
            if rules.groups[ref_gi as usize].count != g.count {
                return err_at(
                    format!("{empty_path}/after_pile/group"),
                    RulesErrorKind::IncompatibleRules,
                    format!(
                        "{:?}: after_pile group {:?} must have the same pile count",
                        g.name, group
                    ),
                );
            }
            Some((ref_gi, *offset))
        }
        _ => None,
    };
    let after_pile_bottom = match &empty {
        EmptyRule::AfterPileBottom {
            group,
            pile,
            offset,
        } => {
            let ref_gi = find_group(
                rules,
                group,
                &format!("{empty_path}/after_pile_bottom/group"),
            )?;
            if *pile >= rules.groups[ref_gi as usize].count {
                return err_at(
                    format!("{empty_path}/after_pile_bottom/pile"),
                    RulesErrorKind::InvalidValue,
                    format!(
                        "{:?}: after_pile_bottom names pile {pile} in {group:?}, which doesn't exist",
                        g.name
                    ),
                );
            }
            Some((ref_gi, *pile, *offset))
        }
        _ => None,
    };
    // Competing foundations and global/hook EffectFlags are filtered after IR compilation.
    let autoplay = g.kind == PileKind::Foundation
        && !g.complete_runs
        && !g.wild_permissive
        && g.min_accept.is_none_or(|m| m <= 1)
        && g.from_pile_map.is_none()
        && g.from_pile_sets.is_none()
        && g.flush_at_len.is_none()
        && g.sum_limit.is_none()
        && !g.match_depth_suit
        && !g.requires_rank_on_prev
        && g.staged_empty.is_none()
        && !g.accept_any_on_single
        && g.empty_match_suit_of.is_none()
        && !g.match_longest_rank
        && !g.lock_build_dir
        && !g.lock_pile_dir
        && !g.unique_suits
        && !g.unique_ranks
        && !g.cyclic_ranks
        && !g.same_suit_group
        && !g.same_rank_group
        && g.rank_sequence.is_empty()
        && g.unrestricted_from.is_none()
        && g.final_from_same_index.is_none()
        && build.by == BuildBy::Suit
        && matches!(build.dir, Dir::Up | Dir::Down)
        && (!build.wrap || max_cards <= pack.nranks as u16)
        && build.blocked_ranks.is_empty()
        && build.gap_ranks.is_empty()
        && build.extra_pairs.is_empty()
        && build.extra_over.is_empty()
        && build.not_over.is_empty()
        && matches!(
            empty,
            EmptyRule::Rank(_) | EmptyRule::DealtBase | EmptyRule::DealtBaseOffset(_)
        );
    let is_same_base = matches!(empty, EmptyRule::SameBase);
    Ok(PileRules {
        build,
        empty,
        moves,
        max_cards,
        min_cards: min_cards.unwrap_or(0),
        max_accept,
        empty_max_accept: empty_max_accept.unwrap_or(max_accept),
        non_empty_max_accept: non_empty_max_accept.unwrap_or(max_accept),
        complete_runs: g.complete_runs,
        autoplay,
        competing_foundation: false,
        sink: moves == MoveUnit::None
            && g.kind != PileKind::Stock
            && !g.requires_rank_on_prev
            && !g.match_longest_rank
            && !g.match_depth_suit
            && g.flush_at_len.is_none()
            && g.pair_flush.is_empty()
            && g.staging.is_none()
            && g.tiered_set.is_none()
            && g.staged_empty.is_none()
            && g.even_segments.is_none()
            && !g.lock_build_dir
            && !g.lock_pile_dir
            && g.rank_sequence.is_empty()
            && g.max_same_rank.is_none()
            && g.sum_limit.is_none()
            && !is_same_base,
        admits,
        empty_suit,
        fits: [0; FACES],
        wild: g.wild.unwrap_or(g.kind != PileKind::Foundation),
        wild_permissive: g.wild_permissive,
        joker_anywhere: g.joker_anywhere,
        min_accept: g.min_accept.unwrap_or(0),
        after_pile,
        after_pile_bottom,
    })
}

pub(super) struct CompiledGroups {
    pub(super) groups: Vec<Group>,
    pub(super) pile_group: Vec<u16>,
    pub(super) pile_rules: Vec<PileRules>,
    pub(super) start: u16,
}

pub(super) fn compile_groups(
    rules: &Rules,
    pack: &CompiledPack,
) -> Result<CompiledGroups, RulesError> {
    if rules.groups.len() > 64 {
        return err_at(
            "/groups",
            RulesErrorKind::CapacityExceeded,
            "at most 64 groups",
        );
    }

    let mut groups = Vec::new();
    let mut pile_group = Vec::new();
    let mut pile_rules = Vec::new();
    let mut start = 0u16;
    for (gi, g) in rules.groups.iter().enumerate() {
        if rules.groups[..gi].iter().any(|h| h.name == g.name) {
            return err_at(
                format!("/groups/{gi}/name"),
                RulesErrorKind::DuplicateGroup,
                format!("two groups named {:?}", g.name),
            );
        }
        if g.count == 0 {
            return err_at(
                format!("/groups/{gi}/count"),
                RulesErrorKind::InvalidCount,
                format!("group {:?} has no piles", g.name),
            );
        }
        let next_start = start
            .checked_add(g.count)
            .filter(|&n| n <= MAX_PILES)
            .ok_or_else(|| {
                RulesError::at(
                    format!("/groups/{gi}/count"),
                    RulesErrorKind::CapacityExceeded,
                    format!("too many piles (at most {MAX_PILES})"),
                )
            })?;
        if matches!(g.kind, PileKind::Stock | PileKind::Waste) && g.count != 1 {
            return err_at(
                format!("/groups/{gi}/count"),
                RulesErrorKind::InvalidCount,
                format!("{:?}: stock and waste groups have exactly one pile", g.name),
            );
        }
        if !g.move_runs_by.is_empty() && (g.moves != Some(MoveUnit::Run) || rules.pack.jokers > 0) {
            return err_at(
                format!("/groups/{gi}/move_runs_by"),
                RulesErrorKind::IncompatibleRules,
                format!(
                    "{:?}: move_runs_by needs moves: run and a pack without jokers",
                    g.name
                ),
            );
        }
        if g.complete_runs && g.kind != PileKind::Foundation {
            return err_at(
                format!("/groups/{gi}/complete_runs"),
                RulesErrorKind::IncompatibleRules,
                format!("{:?}: complete_runs is for foundations", g.name),
            );
        }
        for (oi, o) in g.piles.iter().enumerate() {
            if let Some((pi, &i)) = o.piles.iter().enumerate().find(|&(_, &i)| i >= g.count) {
                return err_at(
                    format!("/groups/{gi}/piles/{oi}/piles/{pi}"),
                    RulesErrorKind::InvalidValue,
                    format!("{:?}: override names pile {i}, which doesn't exist", g.name),
                );
            }
        }
        for i in 0..g.count {
            pile_rules.push(compile_pile_rules(rules, gi, g, i, pack)?);
            pile_group.push(gi as u16);
        }
        let accepts_from = match &g.accepts_from {
            None => u64::MAX,
            Some(names) => resolve_group_mask(rules, names, &format!("/groups/{gi}/accepts_from"))?,
        };
        let empty_accepts_from = match &g.empty_accepts_from {
            None => accepts_from,
            Some(names) => {
                resolve_group_mask(rules, names, &format!("/groups/{gi}/empty_accepts_from"))?
            }
        };
        let unrestricted_from = match &g.unrestricted_from {
            None => 0u64,
            Some(names) => {
                resolve_group_mask(rules, names, &format!("/groups/{gi}/unrestricted_from"))?
            }
        };
        let refill_count = g.refill_count.unwrap_or(1);
        if refill_count == 0 {
            return err_at(
                format!("/groups/{gi}/refill_count"),
                RulesErrorKind::InvalidCount,
                format!("{:?}: refill_count must be at least 1", g.name),
            );
        }
        let refill_from = g
            .refill_from
            .iter()
            .enumerate()
            .map(|(ri, n)| find_group(rules, n, &format!("/groups/{gi}/refill_from/{ri}")))
            .collect::<Result<Vec<_>, _>>()?;
        let final_from_same_index = match &g.final_from_same_index {
            None => None,
            Some(name) => {
                let path = format!("/groups/{gi}/final_from_same_index");
                let ref_gi = find_group(rules, name, &path)?;
                if rules.groups[ref_gi as usize].count != g.count {
                    return err_at(
                        path,
                        RulesErrorKind::IncompatibleRules,
                        format!(
                            "{:?}: final_from_same_index group {:?} must have the same pile count",
                            g.name, name
                        ),
                    );
                }
                Some(ref_gi)
            }
        };
        let empty_match_suit_of = match &g.empty_match_suit_of {
            None => None,
            Some(name) => Some(find_group(
                rules,
                name,
                &format!("/groups/{gi}/empty_match_suit_of"),
            )?),
        };
        let face_down_while_same_index_non_empty = match &g.face_down_while_same_index_non_empty {
            None => None,
            Some(name) => {
                let path = format!("/groups/{gi}/face_down_while_same_index_non_empty");
                let ref_gi = find_group(rules, name, &path)?;
                if rules.groups[ref_gi as usize].count < g.count {
                    return err_at(
                        path,
                        RulesErrorKind::IncompatibleRules,
                        format!(
                            "{:?}: face_down_while_same_index_non_empty group {:?} has fewer piles",
                            g.name, name
                        ),
                    );
                }
                Some(ref_gi)
            }
        };
        let columns = match g.layout {
            Some(Layout::Grid { columns })
            | Some(Layout::GridVertical { columns })
            | Some(Layout::GridBottomOpen { columns }) => Some(columns),
            _ => None,
        };
        if g.fission_shift && columns.is_none() {
            return err_at(
                format!("/groups/{gi}/fission_shift"),
                RulesErrorKind::IncompatibleRules,
                format!("{:?}: fission_shift needs a grid layout", g.name),
            );
        }
        if let Some(sep) = g.even_segments {
            validate_rank(&format!("/groups/{gi}/even_segments"), &g.name, sep)?;
            if columns.is_none() {
                return err_at(
                    format!("/groups/{gi}/even_segments"),
                    RulesErrorKind::IncompatibleRules,
                    format!("{:?}: even_segments needs a grid layout", g.name),
                );
            }
        }
        if g.push_off_bypasses_accept && g.push_off_to.is_empty() {
            return err_at(
                format!("/groups/{gi}/push_off_bypasses_accept"),
                RulesErrorKind::IncompatibleRules,
                format!("{:?}: push_off_bypasses_accept needs push_off_to", g.name),
            );
        }
        let push_off_to = g
            .push_off_to
            .iter()
            .enumerate()
            .map(|(pi, n)| find_group(rules, n, &format!("/groups/{gi}/push_off_to/{pi}")))
            .collect::<Result<Vec<_>, _>>()?;
        let from_pile_sets = match &g.from_pile_sets {
            None => None,
            Some(fps) => {
                let fg = find_group(
                    rules,
                    &fps.group,
                    &format!("/groups/{gi}/from_pile_sets/group"),
                )?;
                for (si, dsts) in fps.to.iter().enumerate() {
                    if let Some((di, &d)) = dsts.iter().enumerate().find(|&(_, &d)| d >= g.count) {
                        return err_at(
                            format!("/groups/{gi}/from_pile_sets/to/{si}/{di}"),
                            RulesErrorKind::InvalidValue,
                            format!(
                                "{:?}: from_pile_sets names pile {d}, which doesn't exist",
                                g.name
                            ),
                        );
                    }
                }
                Some((fg, fps.to.clone()))
            }
        };
        let refill_group_on_leave = match &g.refill_group_on_leave {
            None => None,
            Some(lr) => Some(CompiledLeaveRefill {
                group: find_group(
                    rules,
                    &lr.group,
                    &format!("/groups/{gi}/refill_group_on_leave/group"),
                )?,
                reshuffle_from: lr
                    .reshuffle_from
                    .as_ref()
                    .map(|n| {
                        find_group(
                            rules,
                            n,
                            &format!("/groups/{gi}/refill_group_on_leave/reshuffle_from"),
                        )
                    })
                    .transpose()?,
            }),
        };
        let tiered_set = match &g.tiered_set {
            None => None,
            Some(t) => {
                if g.build.as_ref().is_none_or(|b| b.by == BuildBy::None) {
                    return err_at(
                        format!("/groups/{gi}/tiered_set"),
                        RulesErrorKind::IncompatibleRules,
                        format!(
                            "{:?}: tiered_set needs a build rule other than none",
                            g.name
                        ),
                    );
                }
                if t.joker_value == 0 || t.joker_value > 13 {
                    return err_at(
                        format!("/groups/{gi}/tiered_set/joker_value"),
                        RulesErrorKind::InvalidValue,
                        format!("{:?}: tiered_set joker_value must be 1..=13", g.name),
                    );
                }
                Some(CompiledTieredSet {
                    to: find_group(rules, &t.to, &format!("/groups/{gi}/tiered_set/to"))?,
                    bonus: t.bonus,
                    joker_value: t.joker_value,
                })
            }
        };
        let staged_empty = match &g.staged_empty {
            None => None,
            Some(se) => {
                if se.stride == 0 {
                    return err_at(
                        format!("/groups/{gi}/staged_empty/stride"),
                        RulesErrorKind::InvalidCount,
                        format!("{:?}: staged_empty stride must be at least 1", g.name),
                    );
                }
                let src = find_group(
                    rules,
                    &se.source,
                    &format!("/groups/{gi}/staged_empty/source"),
                )?;
                Some((se.stride, src))
            }
        };
        let staging = match &g.staging {
            None => None,
            Some(st) => {
                validate_rank(
                    &format!("/groups/{gi}/staging/court_from"),
                    "staging court_from",
                    st.court_from,
                )?;
                if rules.pack.jokers > 0 {
                    return err_at(
                        format!("/groups/{gi}/staging"),
                        RulesErrorKind::IncompatibleRules,
                        format!("{:?}: staging doesn't support jokers", g.name),
                    );
                }
                let mut court_set = st.court_set.clone();
                court_set.sort_unstable();
                Some(CompiledStaging {
                    to: find_group(rules, &st.to, &format!("/groups/{gi}/staging/to"))?,
                    court_from: st.court_from,
                    pip_sum: st.pip_sum,
                    pip_courts: st.pip_courts,
                    court_set,
                    distinct_ranks: st.distinct_ranks,
                    max_courts: st.max_courts,
                    cap_pip_sum: st.cap_pip_sum,
                    exact_at_pips: st.exact_at_pips,
                })
            }
        };
        let mut pair_flush = Vec::with_capacity(g.pair_flush.len());
        for (pfi, pf) in g.pair_flush.iter().enumerate() {
            let to_path = format!("/groups/{gi}/pair_flush/{pfi}/to");
            let to = find_group(rules, &pf.to, &to_path)?;
            if rules.groups[to as usize].count as usize != rules.pack.suits.len() {
                return err_at(
                    to_path,
                    RulesErrorKind::InvalidCount,
                    format!(
                        "{:?}: pair_flush group {:?} needs one pile per suit",
                        g.name, pf.to
                    ),
                );
            }
            for (ri, &r) in pf.bottom_ranks.iter().enumerate() {
                validate_rank(
                    &format!("/groups/{gi}/pair_flush/{pfi}/bottom_ranks/{ri}"),
                    "pair_flush",
                    r,
                )?;
            }
            if let Some(r) = pf.first {
                validate_rank(
                    &format!("/groups/{gi}/pair_flush/{pfi}/first"),
                    "pair_flush",
                    r,
                )?;
            }
            let mut suit_pos = [u8::MAX; 4];
            for (i, &su) in rules.pack.suits.iter().enumerate() {
                suit_pos[su as usize] = i as u8;
            }
            pair_flush.push(CompiledPairFlush {
                bottom_ranks: pf.bottom_ranks.clone(),
                to,
                suit_pos,
                first: pf.first,
            });
        }
        if let Some(sl) = &g.sum_limit {
            if sl.values.len() != 13 {
                return err_at(
                    format!("/groups/{gi}/sum_limit/values"),
                    RulesErrorKind::InvalidCount,
                    format!(
                        "{:?}: sum_limit needs 13 values and lift ranks 1..=13",
                        g.name
                    ),
                );
            }
            if let Some((ri, _)) = sl
                .lift_ranks
                .iter()
                .enumerate()
                .find(|&(_, r)| !(1..=13).contains(r))
            {
                return err_at(
                    format!("/groups/{gi}/sum_limit/lift_ranks/{ri}"),
                    RulesErrorKind::InvalidValue,
                    format!(
                        "{:?}: sum_limit needs 13 values and lift ranks 1..=13",
                        g.name
                    ),
                );
            }
        }
        if g.joker_bomb && rules.stock.is_none() {
            return err_at(
                format!("/groups/{gi}/joker_bomb"),
                RulesErrorKind::IncompatibleRules,
                format!("{:?}: joker_bomb needs a stock", g.name),
            );
        }
        let flush_at_len = match &g.flush_at_len {
            None => None,
            Some(f) => {
                if f.len == 0 {
                    return err_at(
                        format!("/groups/{gi}/flush_at_len/len"),
                        RulesErrorKind::InvalidCount,
                        format!("{:?}: flush_at_len len must be at least 1", g.name),
                    );
                }
                let to = find_group(rules, &f.to, &format!("/groups/{gi}/flush_at_len/to"))?;
                let pull_from = match &f.pull_from {
                    None => None,
                    Some(n) => Some(find_group(
                        rules,
                        n,
                        &format!("/groups/{gi}/flush_at_len/pull_from"),
                    )?),
                };
                Some(CompiledFlushAtLen {
                    len: f.len,
                    pull_from,
                    to,
                })
            }
        };
        let secondary_stock = match &g.secondary_stock {
            None => None,
            Some(ss) => {
                if g.count != 1 {
                    return err_at(
                        format!("/groups/{gi}/secondary_stock"),
                        RulesErrorKind::InvalidCount,
                        format!("{:?}: secondary_stock requires a single-pile group", g.name),
                    );
                }
                let to_path = format!("/groups/{gi}/secondary_stock/to");
                let to_gi = find_group(rules, &ss.to, &to_path)?;
                if to_gi as usize == gi {
                    return err_at(
                        to_path,
                        RulesErrorKind::IncompatibleRules,
                        format!("{:?}: secondary_stock can't deal to itself", g.name),
                    );
                }
                if matches!(rules.groups[to_gi as usize].kind, PileKind::Stock) {
                    return err_at(
                        to_path,
                        RulesErrorKind::IncompatibleRules,
                        format!("{:?}: secondary_stock can't deal to the stock", g.name),
                    );
                }
                Some(CompiledSecondaryStock {
                    to: to_gi,
                    unlock_when_to_empty: ss.unlock_when_to_empty,
                    stay_unlocked_below: ss.stay_unlocked_below,
                })
            }
        };
        let grp = Group {
            name: g.name.clone(),
            kind: g.kind,
            start,
            count: g.count,
            accepts_from,
            empty_accepts_from,
            refill_from,
            refill_count,
            symmetric: false,
            symmetric_when_no_stock: false,
            symmetric_when_no_redeal: false,
            sym_classes: Vec::new(),
            columns,
            hidden: false,
            reach: g.reach.clone(),
            reach_both_ways: g.reach_both_ways,
            reach_grid: g.reach_grid,
            accept_whole_from_group: g.accept_whole_from_group,
            run_must_fit_build: g.run_must_fit_build,
            move_fits: Vec::new(),
            repeat_rank: g.repeat_rank,
            dropdown: g.dropdown,
            from_pile_map: match &g.from_pile_map {
                None => None,
                Some(m) => {
                    for (ri, &r) in m.except_ranks.iter().enumerate() {
                        validate_rank(
                            &format!("/groups/{gi}/from_pile_map/except_ranks/{ri}"),
                            &g.name,
                            r,
                        )?;
                    }
                    Some(CompiledFromPileMap {
                        group: find_group(
                            rules,
                            &m.group,
                            &format!("/groups/{gi}/from_pile_map/group"),
                        )?,
                        to: m.to.clone(),
                        only_when_stock_non_empty: m.only_when_stock_non_empty,
                        only_non_empty_dest: m.only_non_empty_dest,
                        except_ranks: m.except_ranks.clone(),
                    })
                }
            },
            clear_tops: match &g.clear_tops {
                None => None,
                Some(c) => Some((
                    find_group(rules, &c.to, &format!("/groups/{gi}/clear_tops/to"))?,
                    c.sum,
                )),
            },
            first_round_bans: {
                let mut v = Vec::new();
                for (bi, b) in g.first_round_bans.iter().enumerate() {
                    let fg = find_group(
                        rules,
                        &b.from_group,
                        &format!("/groups/{gi}/first_round_bans/{bi}/from_group"),
                    )?;
                    for &t in &b.to {
                        for &f in &b.from {
                            v.push((t, fg, f));
                        }
                    }
                }
                v
            },
            row_start: g.row_start,
            replace_on_drop: None,
            compact: g.compact,
            requires_rank_on_prev: g.requires_rank_on_prev,
            match_longest_rank: g.match_longest_rank,
            compact_face_up: g.compact_face_up,
            refill_largest: g.refill_largest,
            refill_on_empty: g.refill_on_empty,
            max_same_rank: g.max_same_rank,
            move_from_frontier: g.move_from_frontier,
            empty_open_after_bases: g.empty_open_after_bases,
            empty_open_when_full: match &g.empty_open_when_full {
                None => None,
                Some(name) => Some(find_group(
                    rules,
                    name,
                    &format!("/groups/{gi}/empty_open_when_full"),
                )?),
            },
            flip_only_last: g.flip_only_last,
            final_from_same_index,
            lock_build_dir: g.lock_build_dir,
            no_flip: g.no_flip,
            refill_same_index: g.refill_same_index,
            refill_nearest: g.refill_nearest,
            require_valid_base: g.require_valid_base,
            swap_bases: g.swap_bases,
            swap_on_waste_match: g.swap_on_waste_match,
            supermove_complete_run: g.supermove_complete_run,
            unrestricted_from,
            lock_pile_dir: g.lock_pile_dir,
            exclude_suit: g.exclude_suit,
            freeze_when_built: g.freeze_when_built,
            accept_on_face_down: g.accept_on_face_down,
            one_way_split: g.one_way_split,
            move_face_down_top: g.move_face_down_top,
            rank_sequence: g.rank_sequence.clone(),
            unique_suits: g.unique_suits,
            unique_ranks: g.unique_ranks,
            cyclic_ranks: g.cyclic_ranks,
            same_suit_group: g.same_suit_group,
            same_rank_group: g.same_rank_group,
            clear_when_full: g
                .clear_when_full
                .as_ref()
                .map(|n| find_group(rules, n, &format!("/groups/{gi}/clear_when_full")))
                .transpose()?,
            clear_same_rank: g.clear_same_rank,
            run_len: g.run_len,
            spill_when_hollow: g.spill_when_hollow,
            auto_foundation_rank: g.auto_foundation_rank,
            no_build_single_while_stock: g.no_build_single_while_stock,
            refill_first_face_down: g.refill_first_face_down,
            face_down_while_same_index_non_empty,
            accept_any_on_single: g.accept_any_on_single,
            empty_match_suit_of,
            grid_vertical: matches!(g.layout, Some(Layout::GridVertical { .. })),
            grid_bottom_open: matches!(g.layout, Some(Layout::GridBottomOpen { .. })),
            push_off_to,
            push_off_bypasses_accept: g.push_off_bypasses_accept,
            fission_shift: g.fission_shift,
            from_pile_sets,
            flush_at_len,
            match_depth_suit: g.match_depth_suit,
            secondary_stock,
            joker_bomb: g.joker_bomb,
            sum_limit: g.sum_limit.clone(),
            refill_divert_ranks: g.refill_divert_ranks.clone(),
            refill_group_on_leave,
            refill_self_on_leave: g.refill_self_on_leave,
            staging,
            tiered_set,
            staged_empty,
            even_segments: g.even_segments,
            pair_flush,
            can_accept_cond: None,
            can_empty_accept_cond: None,
            can_leave_cond: None,
            flip_cond: None,
            refill_cond: None,
            compact_cond: None,
            leave_checks: Vec::new(),
            place_checks: Vec::new(),
            empty_checks: Vec::new(),
            settle_effects: Vec::new(),
            effects: EffectFlags::EMPTY,
            simple_movable: false,
            simple_accept: false,
        };
        groups.push(grp);
        start = next_start;
    }
    check_refill_cycles(&groups)?;
    check_push_off_cycles(&groups)?;
    compile_group_ir(rules, &mut groups, &pile_rules)?;
    Ok(CompiledGroups {
        groups,
        pile_group,
        pile_rules,
        start,
    })
}

fn compile_group_ir(
    rules: &Rules,
    groups: &mut [Group],
    pile_rules: &[PileRules],
) -> Result<(), RulesError> {
    let stock_group = groups
        .iter()
        .position(|g| g.kind == PileKind::Stock)
        .map(|i| i as u16);
    let waste_group = groups
        .iter()
        .position(|g| g.kind == PileKind::Waste)
        .map(|i| i as u16);
    let stock_pile = stock_group.map(|gi| groups[gi as usize].start);
    let waste_pile = waste_group.map(|gi| groups[gi as usize].start);

    for (gi, g) in rules.groups.iter().enumerate() {
        let can_accept_cond = g
            .can_accept_if
            .as_ref()
            .map(|c| {
                compile_cond(
                    c,
                    rules,
                    groups,
                    gi as u16,
                    stock_pile,
                    waste_pile,
                    &format!("/groups/{gi}/can_accept_if"),
                )
            })
            .transpose()?;
        let can_empty_accept_cond = g
            .can_empty_accept_if
            .as_ref()
            .map(|c| {
                compile_cond(
                    c,
                    rules,
                    groups,
                    gi as u16,
                    stock_pile,
                    waste_pile,
                    &format!("/groups/{gi}/can_empty_accept_if"),
                )
            })
            .transpose()?;
        let can_leave_cond = g
            .can_leave_if
            .as_ref()
            .map(|c| {
                compile_cond(
                    c,
                    rules,
                    groups,
                    gi as u16,
                    stock_pile,
                    waste_pile,
                    &format!("/groups/{gi}/can_leave_if"),
                )
            })
            .transpose()?;
        let flip_cond = g
            .flip_if
            .as_ref()
            .map(|c| {
                compile_cond(
                    c,
                    rules,
                    groups,
                    gi as u16,
                    stock_pile,
                    waste_pile,
                    &format!("/groups/{gi}/flip_if"),
                )
            })
            .transpose()?;
        let refill_cond = g
            .refill_if
            .as_ref()
            .map(|c| {
                compile_cond(
                    c,
                    rules,
                    groups,
                    gi as u16,
                    stock_pile,
                    waste_pile,
                    &format!("/groups/{gi}/refill_if"),
                )
            })
            .transpose()?;
        let compact_cond = g
            .compact_if
            .as_ref()
            .map(|c| {
                compile_cond(
                    c,
                    rules,
                    groups,
                    gi as u16,
                    stock_pile,
                    waste_pile,
                    &format!("/groups/{gi}/compact_if"),
                )
            })
            .transpose()?;

        let mut leave_checks = Vec::new();
        if let Some(cond) = can_leave_cond.clone() {
            leave_checks.push(LeaveCheck::Cond {
                cond,
                self_group: gi as u16,
                stock_group,
                waste_group,
                stock_pile,
                waste_pile,
            });
        }
        if let Some(fr) = g.move_from_frontier {
            leave_checks.push(LeaveCheck::MoveFromFrontier(fr));
        }
        if g.freeze_when_built {
            leave_checks.push(LeaveCheck::FreezeWhenBuilt);
        }
        if g.move_face_down_top {
            leave_checks.push(LeaveCheck::MoveFaceDownTop);
        }
        if rules
            .choose_base
            .as_ref()
            .is_some_and(|cb| cb.lock_until_base.contains(&g.name))
        {
            leave_checks.push(LeaveCheck::ChooseBaseLock);
        }

        let mut place_checks = Vec::new();
        if let Some(cond) = can_accept_cond.clone() {
            place_checks.push(PlaceCheck::Cond {
                cond,
                self_group: gi as u16,
                stock_group,
                waste_group,
                stock_pile,
                waste_pile,
            });
        }
        if g.reach.is_some() {
            place_checks.push(PlaceCheck::Reach);
        }
        if g.accept_whole_from_group {
            place_checks.push(PlaceCheck::AcceptWholeFromGroup);
        }
        if g.run_must_fit_build {
            place_checks.push(PlaceCheck::RunMustFitBuild);
        }
        if let Some(m) = &g.from_pile_map {
            place_checks.push(PlaceCheck::FromPileMap {
                only_when_stock_non_empty: m.only_when_stock_non_empty,
            });
        }
        if g.from_pile_sets.is_some() {
            place_checks.push(PlaceCheck::FromPileSets);
        }
        if g.one_way_split.is_some() {
            place_checks.push(PlaceCheck::OneWaySplit);
        }
        if !g.first_round_bans.is_empty() {
            place_checks.push(PlaceCheck::FirstRoundBans);
        }
        if matches!(g.layout, Some(Layout::GridBottomOpen { .. })) {
            place_checks.push(PlaceCheck::GridBottomOpen);
        }
        if g.require_valid_base {
            place_checks.push(PlaceCheck::RequireValidBase);
        }
        if g.no_build_single_while_stock {
            place_checks.push(PlaceCheck::NoBuildSingleWhileStock);
        }
        if g.accept_any_on_single {
            place_checks.push(PlaceCheck::AcceptAnyOnSingle);
        }
        if g.match_depth_suit {
            place_checks.push(PlaceCheck::MatchDepthSuit);
        }
        if g.match_longest_rank {
            place_checks.push(PlaceCheck::MatchLongestRank);
        }
        if g.requires_rank_on_prev {
            place_checks.push(PlaceCheck::RequiresRankOnPrev);
        }
        if g.max_same_rank.is_some() {
            place_checks.push(PlaceCheck::MaxSameRank);
        }
        if g.sum_limit.is_some() {
            place_checks.push(PlaceCheck::SumLimit);
        }
        if g.staging.is_some() {
            place_checks.push(PlaceCheck::Staging);
        }
        if g.tiered_set.is_some() {
            place_checks.push(PlaceCheck::TieredSet);
        }
        if g.accept_on_face_down {
            place_checks.push(PlaceCheck::AcceptOnFaceDown);
        }
        if g.lock_build_dir {
            place_checks.push(PlaceCheck::LockBuildDir);
        }
        if g.lock_pile_dir {
            place_checks.push(PlaceCheck::LockPileDir);
        }
        if g.repeat_rank.is_some() {
            place_checks.push(PlaceCheck::RepeatRank);
        }
        if !g.rank_sequence.is_empty() {
            place_checks.push(PlaceCheck::RankSequence);
        }
        if g.unrestricted_from.is_some() {
            place_checks.push(PlaceCheck::UnrestrictedFrom);
        }
        if g.final_from_same_index.is_some() {
            place_checks.push(PlaceCheck::FinalFromSameIndex);
        }
        if g.replace_on_drop.is_some() {
            place_checks.push(PlaceCheck::ReplaceOnDrop);
        }
        if !g.push_off_to.is_empty() {
            place_checks.push(PlaceCheck::PushOffTo);
        }
        if g.swap_bases.is_some() {
            place_checks.push(PlaceCheck::SwapBases);
        }
        if g.swap_on_waste_match.is_some() {
            place_checks.push(PlaceCheck::SwapOnWasteMatch);
        }
        if g.wild_permissive {
            place_checks.push(PlaceCheck::WildPermissive);
        }
        if g.joker_anywhere {
            place_checks.push(PlaceCheck::JokerAnywhere);
        }
        if g.joker_only {
            place_checks.push(PlaceCheck::JokerOnly);
        }
        if g.min_accept.is_some_and(|m| m > 1) {
            place_checks.push(PlaceCheck::MinAcceptGt1);
        }

        let mut empty_checks = Vec::new();
        if let Some(cond) = can_empty_accept_cond.clone() {
            empty_checks.push(EmptyCheck::Cond {
                cond,
                self_group: gi as u16,
                stock_group,
                waste_group,
                stock_pile,
                waste_pile,
            });
        }
        for p in groups[gi].piles() {
            match pile_rules[p as usize].empty {
                EmptyRule::AfterLeft { .. } => empty_checks.push(EmptyCheck::AfterLeft),
                EmptyRule::AfterNeighbor { .. } => empty_checks.push(EmptyCheck::AfterNeighbor),
                EmptyRule::AfterRing { .. } => empty_checks.push(EmptyCheck::AfterRing),
                EmptyRule::AfterPile { .. } => empty_checks.push(EmptyCheck::AfterPile),
                EmptyRule::AfterPileBottom { .. } => empty_checks.push(EmptyCheck::AfterPileBottom),
                EmptyRule::SameBase => empty_checks.push(EmptyCheck::SameBase),
                _ => {}
            }
        }
        if g.unique_suits {
            empty_checks.push(EmptyCheck::UniqueSuits);
        }
        if g.unique_ranks {
            empty_checks.push(EmptyCheck::UniqueRanks);
        }
        if g.cyclic_ranks {
            empty_checks.push(EmptyCheck::CyclicRanks);
        }
        if g.same_suit_group {
            empty_checks.push(EmptyCheck::SameSuitGroup);
        }
        if g.same_rank_group {
            empty_checks.push(EmptyCheck::SameRankGroup);
        }
        if g.empty_open_after_bases.is_some() {
            empty_checks.push(EmptyCheck::EmptyOpenAfterBases);
        }
        if g.empty_open_when_full.is_some() {
            empty_checks.push(EmptyCheck::EmptyOpenWhenFull);
        }
        if g.empty_match_suit_of.is_some() {
            empty_checks.push(EmptyCheck::EmptyMatchSuitOf);
        }
        if g.staged_empty.is_some() {
            empty_checks.push(EmptyCheck::StagedEmpty);
        }
        if g.even_segments.is_some() {
            empty_checks.push(EmptyCheck::EvenSegments);
        }

        let mut settle_effects = Vec::new();
        if let Some(cond) = flip_cond.clone() {
            settle_effects.push(SettleEffect::FlipCond {
                cond,
                self_group: gi as u16,
                stock_group,
                waste_group,
                stock_pile,
                waste_pile,
            });
        }
        if let Some(cond) = refill_cond.clone() {
            settle_effects.push(SettleEffect::RefillCond {
                cond,
                self_group: gi as u16,
                stock_group,
                waste_group,
                stock_pile,
                waste_pile,
            });
        }
        if let Some(cond) = compact_cond.clone() {
            settle_effects.push(SettleEffect::CompactCond {
                cond,
                self_group: gi as u16,
                stock_group,
                waste_group,
                stock_pile,
                waste_pile,
            });
        }
        if g.compact {
            settle_effects.push(SettleEffect::Compact);
        }
        if g.compact_face_up {
            settle_effects.push(SettleEffect::CompactFaceUp);
        }
        if !g.refill_from.is_empty() {
            settle_effects.push(SettleEffect::RefillFrom {
                positional: g.refill_same_index || g.refill_nearest,
            });
        }
        if g.face_down_while_same_index_non_empty.is_some() {
            settle_effects.push(SettleEffect::FaceDownWhileSameIndexNonEmpty);
        }
        if g.clear_when_full.is_some() {
            settle_effects.push(SettleEffect::ClearWhenFull);
        }
        if g.clear_tops.is_some() {
            settle_effects.push(SettleEffect::ClearTops);
        }
        if g.auto_foundation_rank.is_some() {
            settle_effects.push(SettleEffect::AutoFoundationRank);
        }
        if g.spill_when_hollow {
            settle_effects.push(SettleEffect::SpillWhenHollow);
        }
        if g.fission_shift {
            settle_effects.push(SettleEffect::FissionShift);
        }
        if g.flush_at_len.is_some() {
            settle_effects.push(SettleEffect::FlushAtLen);
        }
        if !g.pair_flush.is_empty() {
            settle_effects.push(SettleEffect::PairFlush);
        }
        if g.staging.is_some() {
            settle_effects.push(SettleEffect::Staging);
        }
        if g.tiered_set.is_some() {
            settle_effects.push(SettleEffect::TieredSet);
        }
        if g.staged_empty.is_some() {
            settle_effects.push(SettleEffect::StagedEmpty);
        }
        if g.refill_group_on_leave.is_some() {
            settle_effects.push(SettleEffect::RefillGroupOnLeave);
        }
        if g.refill_self_on_leave {
            settle_effects.push(SettleEffect::RefillSelfOnLeave);
        }
        if g.joker_bomb {
            settle_effects.push(SettleEffect::JokerBomb);
        }

        let mut effects = EffectFlags::EMPTY;
        for c in &leave_checks {
            effects |= c.effects();
        }
        for c in &place_checks {
            effects |= c.effects();
        }
        for c in &empty_checks {
            effects |= c.effects();
        }
        for c in &settle_effects {
            effects |= c.effects();
        }
        if g.secondary_stock.is_some() {
            effects |= DealCheck::SecondaryStock.effects();
        }

        let grp = &mut groups[gi];
        grp.can_accept_cond = can_accept_cond;
        grp.can_empty_accept_cond = can_empty_accept_cond;
        grp.can_leave_cond = can_leave_cond;
        grp.flip_cond = flip_cond;
        grp.refill_cond = refill_cond;
        grp.compact_cond = compact_cond;
        grp.leave_checks = leave_checks;
        grp.place_checks = place_checks;
        grp.empty_checks = empty_checks;
        grp.settle_effects = settle_effects;
        grp.effects = effects;
        grp.symmetric = g.layout.is_none()
            && g.piles.is_empty()
            && !effects.contains(EffectFlags::BREAKS_GROUP_SYMMETRY);
    }
    Ok(())
}

/// Groups that refill others or are referenced by index (`after_pile` / `final_from_same_index` /
/// `SameIndex` / `Slice`) are read by pile position, so their order matters.
pub(super) fn mark_positional_sources(
    groups: &mut [Group],
    pile_rules: &[PileRules],
    stock: Option<&Stock>,
) -> Vec<bool> {
    let mut is_refill_source = vec![false; groups.len()];
    let mut mark = |groups: &mut [Group], gi: usize, require_multi: bool| {
        if !require_multi || groups[gi].count > 1 {
            groups[gi].symmetric = false;
            groups[gi].symmetric_when_no_stock = false;
            groups[gi].symmetric_when_no_redeal = false;
            is_refill_source[gi] = true;
        }
    };
    let mut asym = vec![false; groups.len()];
    for i in 0..groups.len() {
        for r in groups[i].refill_from.clone() {
            mark(groups, r as usize, true);
        }
        if let Some(r) = groups[i].final_from_same_index {
            mark(groups, r as usize, true);
        }
        if let Some(r) = groups[i].empty_match_suit_of {
            mark(groups, r as usize, true);
            mark(groups, i, true);
        }
        if let Some(r) = groups[i].face_down_while_same_index_non_empty {
            mark(groups, r as usize, false);
            mark(groups, i, false);
        }
        if let Some(m) = &groups[i].from_pile_map {
            mark(groups, m.group as usize, true);
            mark(groups, i, false);
        }
        if let Some((r, _)) = &groups[i].from_pile_sets {
            mark(groups, *r as usize, true);
            mark(groups, i, false);
        }
        if let Some(ss) = &groups[i].secondary_stock {
            mark(groups, ss.to as usize, true);
        }
        for pf in groups[i].pair_flush.clone() {
            mark(groups, pf.to as usize, true);
        }
        if let Some(t) = groups[i].tiered_set {
            mark(groups, t.to as usize, true);
        }
        for p in groups[i].piles() {
            if let Some((r, _)) = pile_rules[p as usize].after_pile {
                mark(groups, r as usize, true);
                mark(groups, i, false);
            }
            if let Some((r, _, _)) = pile_rules[p as usize].after_pile_bottom {
                mark(groups, r as usize, true);
                mark(groups, i, false);
            }
        }
        for cond in [
            &groups[i].can_accept_cond,
            &groups[i].can_empty_accept_cond,
            &groups[i].can_leave_cond,
            &groups[i].flip_cond,
            &groups[i].refill_cond,
            &groups[i].compact_cond,
        ]
        .into_iter()
        .flatten()
        {
            cond.collect_asymmetric_groups(i as u16, &mut asym);
        }
    }
    if let Some(st) = stock {
        if let Some(cond) = &st.can_deal_cond {
            let sg = groups.iter().position(|g| g.start == st.pile).unwrap_or(0) as u16;
            cond.collect_asymmetric_groups(sg, &mut asym);
        }
    }
    for (gi, is_asym) in asym.into_iter().enumerate() {
        if is_asym {
            mark(groups, gi, true);
        }
    }
    is_refill_source
}
