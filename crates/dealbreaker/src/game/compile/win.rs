//! Compilation of layout covering graphs, removal rules, and win conditions.

use crate::rules::*;

use super::super::{err_at, Group, PileRules, Removal, RulesError, RulesErrorKind, Win};
use super::{find_group, resolve_group_mask};

pub(super) fn compile_covers(
    rules: &Rules,
    groups: &[Group],
    npiles: usize,
) -> Result<(Vec<Vec<u16>>, bool), RulesError> {
    let mut covered_by = vec![Vec::new(); npiles];
    let mut has_covers = false;
    for (gi, g) in rules.groups.iter().enumerate() {
        let Some(layout) = &g.layout else { continue };
        match layout {
            Layout::Grid { columns } => {
                if *columns == 0 || g.count % columns != 0 {
                    return err_at(
                        format!("/groups/{gi}/layout"),
                        RulesErrorKind::InvalidCount,
                        format!("{:?}: a grid's piles must fill whole rows", g.name),
                    );
                }
                continue;
            }
            Layout::GridVertical { columns } => {
                if *columns == 0 || g.count % columns != 0 {
                    return err_at(
                        format!("/groups/{gi}/layout"),
                        RulesErrorKind::InvalidCount,
                        format!("{:?}: a grid's piles must fill whole rows", g.name),
                    );
                }
                has_covers = true;
                continue;
            }
            Layout::GridBottomOpen { columns } if *columns == 0 || g.count % columns != 0 => {
                return err_at(
                    format!("/groups/{gi}/layout"),
                    RulesErrorKind::InvalidCount,
                    format!("{:?}: a grid's piles must fill whole rows", g.name),
                );
            }
            _ => {}
        }
        has_covers = true;
        let base = groups[gi].start;
        let local = layout_covers(layout, g.count).map_err(|(subpath, kind, e)| {
            RulesError::at(
                format!("/groups/{gi}/layout{subpath}"),
                kind,
                format!("{:?}: {e}", g.name),
            )
        })?;
        for (i, cov) in local.into_iter().enumerate() {
            covered_by[base as usize + i] = cov.into_iter().map(|c| base + c).collect();
        }
    }
    Ok((covered_by, has_covers))
}

pub(super) fn compile_removals(
    rules: &Rules,
    groups: &mut [Group],
    is_refill_source: &mut [bool],
) -> Result<Vec<Removal>, RulesError> {
    let mut removal = Vec::new();
    for (ri, r) in rules.removal.iter().enumerate() {
        match &r.kind {
            RemovalKind::BetweenMatch { max_len } => {
                if *max_len == 0 || *max_len > 4 {
                    return err_at(
                        format!("/removal/{ri}/kind/between_match/max_len"),
                        RulesErrorKind::InvalidCount,
                        "between_match max_len must be 1..=4",
                    );
                }
            }
            RemovalKind::ContiguousSumMultiple { divisor, max_len } => {
                if *divisor == 0 {
                    return err_at(
                        format!("/removal/{ri}/kind/contiguous_sum_multiple/divisor"),
                        RulesErrorKind::InvalidCount,
                        "contiguous_sum_multiple divisor must be at least 1",
                    );
                }
                if *max_len == 0 {
                    return err_at(
                        format!("/removal/{ri}/kind/contiguous_sum_multiple/max_len"),
                        RulesErrorKind::InvalidCount,
                        "contiguous_sum_multiple max_len must be at least 1",
                    );
                }
                if let Some(min) = r.min_len {
                    if min == 0 || min > *max_len {
                        return err_at(
                            format!("/removal/{ri}/min_len"),
                            RulesErrorKind::InvalidCount,
                            "contiguous_sum_multiple min_len must be 1..=max_len",
                        );
                    }
                }
                if let Some(ms) = r.max_sum {
                    if ms == 0 {
                        return err_at(
                            format!("/removal/{ri}/max_sum"),
                            RulesErrorKind::InvalidCount,
                            "contiguous_sum_multiple max_sum must be at least 1",
                        );
                    }
                }
            }
            _ => {}
        }
        let from = resolve_group_mask(rules, &r.from, &format!("/removal/{ri}/from"))?;
        let positional = r.adjacent.is_some()
            || matches!(
                r.kind,
                RemovalKind::ReachSuitOrRank { .. }
                    | RemovalKind::BetweenMatch { .. }
                    | RemovalKind::ContiguousSumMultiple { .. }
            );
        if positional {
            for (gi, g) in groups.iter_mut().enumerate() {
                if from & (1 << gi) != 0 && g.count > 1 {
                    g.symmetric = false;
                    g.symmetric_when_no_stock = false;
                    g.symmetric_when_no_redeal = false;
                    is_refill_source[gi] = true;
                }
            }
        }
        let adjacent = match r.adjacent {
            None => None,
            Some(a) => {
                let [name] = r.from.as_slice() else {
                    return err_at(
                        format!("/removal/{ri}/from"),
                        RulesErrorKind::IncompatibleRules,
                        "adjacent removal takes cards from exactly one grid group",
                    );
                };
                let gi = find_group(rules, name, &format!("/removal/{ri}/from/0"))?;
                if groups[gi as usize].columns.is_none() {
                    return err_at(
                        format!("/removal/{ri}/adjacent"),
                        RulesErrorKind::IncompatibleRules,
                        format!("adjacent removal needs {name:?} to have a grid layout"),
                    );
                }
                Some((a, gi))
            }
        };
        removal.push(Removal {
            kind: r.kind.clone(),
            from,
            to: groups[find_group(rules, &r.to, &format!("/removal/{ri}/to"))? as usize].start,
            adjacent,
            exclude_ranks: r.exclude_ranks.clone(),
            needs_latch: r.needs_latch,
            min_len: r.min_len,
            max_sum: r.max_sum,
            face_ten: r.face_ten,
        });
    }
    Ok(removal)
}

pub(super) fn compile_win(
    rules: &Rules,
    groups: &[Group],
    pile_rules: &[PileRules],
) -> Result<Win, RulesError> {
    match &rules.win {
        WinRule::AllOnFoundations => {
            if !groups.iter().any(|g| g.kind == PileKind::Foundation) {
                return err_at(
                    "/win",
                    RulesErrorKind::IncompatibleRules,
                    "win is all_on_foundations but there are no foundations",
                );
            }
            Ok(Win::AllOnFoundations)
        }
        WinRule::Empty(names) => Ok(Win::Empty(
            names
                .iter()
                .enumerate()
                .map(|(i, n)| find_group(rules, n, &format!("/win/empty/{i}")))
                .collect::<Result<_, _>>()?,
        )),
        WinRule::PilesEmpty {
            group,
            piles,
            empty,
        } => Ok(Win::PilesEmpty(
            find_group(rules, group, "/win/piles_empty/group")?,
            piles.clone(),
            empty
                .iter()
                .enumerate()
                .map(|(i, n)| find_group(rules, n, &format!("/win/piles_empty/empty/{i}")))
                .collect::<Result<_, _>>()?,
        )),
        WinRule::RingRuns {
            group,
            runs,
            length,
        } => Ok(Win::RingRuns(
            find_group(rules, group, "/win/ring_runs/group")?,
            *runs,
            *length,
        )),
        WinRule::Count { group, cards } => Ok(Win::Count(
            find_group(rules, group, "/win/count/group")?,
            *cards,
        )),
        WinRule::CountAndEmpty {
            group,
            cards,
            empty,
        } => Ok(Win::CountAndEmpty(
            find_group(rules, group, "/win/count_and_empty/group")?,
            *cards,
            empty
                .iter()
                .enumerate()
                .map(|(i, n)| find_group(rules, n, &format!("/win/count_and_empty/empty/{i}")))
                .collect::<Result<_, _>>()?,
        )),
        WinRule::CountAndSpread {
            group,
            cards,
            spread,
        } => Ok(Win::CountAndSpread(
            find_group(rules, group, "/win/count_and_spread/group")?,
            *cards,
            find_group(rules, spread, "/win/count_and_spread/spread")?,
        )),
        WinRule::AtMostPiles { group, piles } => Ok(Win::AtMostPiles(
            find_group(rules, group, "/win/at_most_piles/group")?,
            *piles,
        )),
        WinRule::Rows { group, length } | WinRule::RowsBuilt { group, length, .. } => {
            let var = if matches!(rules.win, WinRule::Rows { .. }) {
                "rows"
            } else {
                "rows_built"
            };
            let group_path = format!("/win/{var}/group");
            let gi = find_group(rules, group, &group_path)?;
            let g = &groups[gi as usize];
            let cols = g.columns.ok_or_else(|| {
                RulesError::at(
                    &group_path,
                    RulesErrorKind::IncompatibleRules,
                    format!("win by rows needs {group:?} to have a grid layout"),
                )
            })?;
            let first = match pile_rules[g.start as usize].empty {
                EmptyRule::AfterLeft { first } => first,
                EmptyRule::AfterNeighbor { first } if first != 0 => first,
                _ => match g.row_start {
                    Some(first) => first,
                    None => {
                        return err_at(
                            group_path,
                            RulesErrorKind::IncompatibleRules,
                            format!(
                                "win by rows needs {group:?} to use the after_left or after_neighbor empty rule, or set row_start"
                            ),
                        )
                    }
                },
            };
            let len = length.unwrap_or(cols - 1);
            if len > cols {
                return err_at(
                    format!("/win/{var}/length"),
                    RulesErrorKind::InvalidCount,
                    "rows win: length longer than a row",
                );
            }
            Ok(Win::Rows(gi, len, first))
        }
        WinRule::Score { at_least } => {
            if rules.score.is_none() {
                return err_at(
                    "/win",
                    RulesErrorKind::IncompatibleRules,
                    "win by score needs a score rule",
                );
            }
            Ok(Win::Score(*at_least))
        }
        WinRule::RoundScore { at_least } => {
            if rules.rounds.is_none() {
                return err_at(
                    "/win",
                    RulesErrorKind::IncompatibleRules,
                    "round_score needs rounds",
                );
            }
            Ok(Win::RoundScore(*at_least))
        }
        WinRule::AllFull { group } => Ok(Win::AllFull(find_group(
            rules,
            group,
            "/win/all_full/group",
        )?)),
        WinRule::EachRowScore { at_least } => {
            if rules.score.is_none() {
                return err_at(
                    "/win",
                    RulesErrorKind::IncompatibleRules,
                    "each_row_score needs a score rule",
                );
            }
            Ok(Win::EachRowScore(*at_least))
        }
        WinRule::PackOrder { group } => {
            let gi = find_group(rules, group, "/win/pack_order/group")?;
            let n = rules.pack.suits.len() * rules.pack.ranks.len();
            if rules.groups[gi as usize].count as usize != n {
                return err_at(
                    "/win/pack_order/group",
                    RulesErrorKind::InvalidCount,
                    "pack_order: the group needs one pile per card of the pack",
                );
            }
            Ok(Win::PackOrder(gi))
        }
        WinRule::ColorSplit { group, red } => {
            let gi = find_group(rules, group, "/win/color_split/group")?;
            if *red > rules.groups[gi as usize].count {
                return err_at(
                    "/win/color_split/red",
                    RulesErrorKind::InvalidCount,
                    "color_split: more red piles than the group has",
                );
            }
            Ok(Win::ColorSplit(gi, *red))
        }
        WinRule::PilesBuilt {
            group,
            length,
            build,
            empty,
            non_empty,
            pile,
            bottom,
        } => {
            let gi = find_group(rules, group, "/win/piles_built/group")?;
            if let Some(pi) = pile {
                if *pi >= groups[gi as usize].count {
                    return err_at(
                        "/win/piles_built/pile",
                        RulesErrorKind::InvalidValue,
                        format!("piles_built win: pile index {pi} out of range for {group:?}"),
                    );
                }
            }
            let empty_gs = empty
                .iter()
                .enumerate()
                .map(|(i, n)| find_group(rules, n, &format!("/win/piles_built/empty/{i}")))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Win::PilesBuilt {
                group: gi,
                length: *length,
                has_build: build.is_some(),
                empty: empty_gs,
                non_empty: *non_empty,
                pile: *pile,
                bottom: *bottom,
            })
        }
        WinRule::AllIsolated { group, empty } => {
            let gi = find_group(rules, group, "/win/all_isolated/group")?;
            if groups[gi as usize].columns.is_none() {
                return err_at(
                    "/win/all_isolated/group",
                    RulesErrorKind::IncompatibleRules,
                    format!("all_isolated win needs {group:?} to have a grid layout"),
                );
            }
            let empty_gs = empty
                .iter()
                .enumerate()
                .map(|(i, n)| find_group(rules, n, &format!("/win/all_isolated/empty/{i}")))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Win::AllIsolated {
                group: gi,
                empty: empty_gs,
            })
        }
        WinRule::TargetCard {
            group,
            discard,
            cards,
            exclude_piles,
        } => {
            if rules.aux.is_some() || rules.rounds.is_some() {
                return err_at(
                    "/win",
                    RulesErrorKind::IncompatibleRules,
                    "target_card win cannot be combined with aux or rounds",
                );
            }
            let gi = find_group(rules, group, "/win/target_card/group")?;
            let di = find_group(rules, discard, "/win/target_card/discard")?;
            if groups[gi as usize].count == 0 {
                return err_at(
                    "/win/target_card/group",
                    RulesErrorKind::InvalidCount,
                    format!("target_card win: {group:?} has no piles"),
                );
            }
            if *exclude_piles > groups[gi as usize].count {
                return err_at(
                    "/win/target_card/exclude_piles",
                    RulesErrorKind::InvalidCount,
                    format!(
                        "target_card win: exclude_piles ({exclude_piles}) exceeds piles in {group:?}"
                    ),
                );
            }
            if rules.pack.suits.len() * rules.pack.ranks.len() == 0 {
                return err_at(
                    "/pack",
                    RulesErrorKind::IncompatibleRules,
                    "target_card win requires non-joker cards in the pack",
                );
            }
            Ok(Win::TargetCard {
                group: gi,
                discard: di,
                cards: *cards,
                exclude_piles: *exclude_piles,
            })
        }
    }
}

/// Which piles cover which, within a group, for a layout.
fn layout_covers(
    layout: &Layout,
    count: u16,
) -> Result<Vec<Vec<u16>>, (&'static str, RulesErrorKind, String)> {
    match layout {
        Layout::Pyramid { rows } => {
            let rows = *rows as u32;
            let need = rows * (rows + 1) / 2;
            if need != count as u32 {
                return Err((
                    "",
                    RulesErrorKind::InvalidCount,
                    format!("a {rows}-row pyramid has {need} piles, not {count}"),
                ));
            }
            let rows = rows as u16;
            let mut v = Vec::with_capacity(count as usize);
            for r in 0..rows {
                for i in 0..=r {
                    if r + 1 < rows {
                        let next = (r + 1) * (r + 2) / 2;
                        v.push(vec![next + i, next + i + 1]);
                    } else {
                        v.push(vec![]);
                    }
                }
            }
            Ok(v)
        }
        Layout::TriPeaks => {
            if count != 28 {
                return Err((
                    "",
                    RulesErrorKind::InvalidCount,
                    "TriPeaks has 28 piles".into(),
                ));
            }
            // Rows: 3 peaks (0..3), 6 (3..9), 9 (9..18), 10 (18..28).
            let mut v = vec![Vec::new(); 28];
            for p in 0..3u16 {
                v[p as usize] = vec![3 + 2 * p, 4 + 2 * p];
            }
            for j in 0..6u16 {
                let (peak, k) = (j / 2, j % 2);
                let below = 9 + peak * 3 + k;
                v[3 + j as usize] = vec![below, below + 1];
            }
            for j in 0..9u16 {
                v[9 + j as usize] = vec![18 + j, 19 + j];
            }
            Ok(v)
        }
        Layout::Grid { .. } | Layout::GridVertical { .. } => Ok(vec![Vec::new(); count as usize]),
        Layout::GridBottomOpen { columns } => Ok((0..count)
            .map(|i| {
                if i + columns < count {
                    vec![i + columns]
                } else {
                    Vec::new()
                }
            })
            .collect()),
        Layout::Covers { covered_by } => {
            if covered_by.len() != count as usize {
                return Err((
                    "/covers/covered_by",
                    RulesErrorKind::InvalidCount,
                    "covered_by needs one entry per pile".into(),
                ));
            }
            for c in covered_by.iter().flatten() {
                if *c >= count {
                    return Err((
                        "/covers/covered_by",
                        RulesErrorKind::InvalidValue,
                        format!("covered_by names pile {c}, which doesn't exist"),
                    ));
                }
            }
            Ok(covered_by.clone())
        }
    }
}
