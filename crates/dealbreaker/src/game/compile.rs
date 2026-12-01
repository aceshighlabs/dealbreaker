//! Compiling [`Rules`] into lookup tables and validating rule consistency.

use crate::card::{Card, FACES, JOKER, REAL_FACES};
use crate::rules::*;

use super::ir::{
    compile_cond, DealCheck, EffectFlags, EmptyCheck, GlobalEffect, LeaveCheck, PlaceCheck,
    SettleEffect,
};
use super::{
    err_at, CompiledChooseBase, CompiledFlushAtLen, CompiledFromPileMap, CompiledLeaveRefill,
    CompiledPairFlush, CompiledSecondaryStock, CompiledStaging, CompiledTieredSet, Game, Group,
    PileRules, Redeal, Removal, Rounds, RulesError, RulesErrorKind, Stock, Win,
};

const MAX_PILES: u16 = 1024;

fn validate_rank(path: &str, ctx: &str, r: u8) -> Result<(), RulesError> {
    if !(1..=13).contains(&r) {
        return err_at(
            path,
            RulesErrorKind::InvalidValue,
            format!("{ctx}: rank {r} is not 1..=13"),
        );
    }
    Ok(())
}

fn check_refill_cycles(groups: &[Group]) -> Result<(), RulesError> {
    // 0 = unvisited, 1 = visiting (on stack), 2 = visited.
    let mut state = vec![0u8; groups.len()];
    fn dfs(u: usize, groups: &[Group], state: &mut [u8]) -> bool {
        state[u] = 1;
        for &v in &groups[u].refill_from {
            let v = v as usize;
            if state[v] == 1 || (state[v] == 0 && dfs(v, groups, state)) {
                return true;
            }
        }
        state[u] = 2;
        false
    }
    for i in 0..groups.len() {
        if state[i] == 0 && dfs(i, groups, &mut state) {
            return err_at(
                format!("/groups/{i}/refill_from"),
                RulesErrorKind::IncompatibleRules,
                "refill_from cannot contain cycles",
            );
        }
    }
    Ok(())
}

fn check_push_off_cycles(groups: &[Group]) -> Result<(), RulesError> {
    let mut state = vec![0u8; groups.len()];
    fn dfs(u: usize, groups: &[Group], state: &mut [u8]) -> bool {
        state[u] = 1;
        for &v in &groups[u].push_off_to {
            let v = v as usize;
            if state[v] == 1 || (state[v] == 0 && dfs(v, groups, state)) {
                return true;
            }
        }
        state[u] = 2;
        false
    }
    for i in 0..groups.len() {
        if state[i] == 0 && dfs(i, groups, &mut state) {
            return err_at(
                format!("/groups/{i}/push_off_to"),
                RulesErrorKind::IncompatibleRules,
                "push_off_to cannot contain cycles",
            );
        }
    }
    Ok(())
}

struct CompiledPack {
    rank_idx: [u8; 14],
    in_pack: [bool; FACES],
    rank_faces: [u64; 14],
    suit_faces: [u64; 4],
    nranks: u8,
    total_cards: u16,
    first_rank: u8,
    last_rank: u8,
}

fn compile_pack(pack: &Pack) -> Result<CompiledPack, RulesError> {
    if pack.copies == 0 {
        return err_at(
            "/pack/copies",
            RulesErrorKind::InvalidCount,
            "the pack is empty",
        );
    }
    if pack.suits.is_empty() {
        return err_at(
            "/pack/suits",
            RulesErrorKind::InvalidCount,
            "the pack is empty",
        );
    }
    if pack.ranks.is_empty() {
        return err_at(
            "/pack/ranks",
            RulesErrorKind::InvalidCount,
            "the pack is empty",
        );
    }
    let mut rank_idx = [255u8; 14];
    for (i, &r) in pack.ranks.iter().enumerate() {
        if !(1..=13).contains(&r) {
            return err_at(
                format!("/pack/ranks/{i}"),
                RulesErrorKind::InvalidValue,
                format!("rank {r} is not 1..=13"),
            );
        }
        if rank_idx[r as usize] != 255 {
            return err_at(
                format!("/pack/ranks/{i}"),
                RulesErrorKind::InvalidValue,
                format!("rank {r} listed twice"),
            );
        }
        rank_idx[r as usize] = i as u8;
    }
    let mut in_pack = [false; FACES];
    for &s in &pack.suits {
        for &r in &pack.ranks {
            in_pack[Card::new(s, r).face() as usize] = true;
        }
    }
    in_pack[JOKER as usize] = pack.jokers > 0;
    let mut rank_faces = [0u64; 14];
    let mut suit_faces = [0u64; 4];
    for f in 0..JOKER {
        let c = Card::from_face(f);
        rank_faces[c.rank() as usize] |= 1 << f;
        suit_faces[c.suit() as usize] |= 1 << f;
    }
    let nranks = pack.ranks.len() as u8;
    let total = pack.len();
    if total > u16::MAX as usize || pack.copies as usize * pack.suits.len() > 255 {
        return err_at("/pack", RulesErrorKind::CapacityExceeded, "pack too large");
    }
    let first_rank = pack.ranks[0];
    let last_rank = *pack.ranks.last().expect("pack.ranks is non-empty");
    Ok(CompiledPack {
        rank_idx,
        in_pack,
        rank_faces,
        suit_faces,
        nranks,
        total_cards: total as u16,
        first_rank,
        last_rank,
    })
}

fn compile_rounds(
    rules: &Rules,
    groups: &mut [Group],
    rr: &RoundRules,
    stock_pile: Option<u16>,
) -> Result<Rounds, RulesError> {
    if stock_pile.is_none() || rules.stock.is_none() {
        return err_at(
            "/rounds",
            RulesErrorKind::IncompatibleRules,
            "rounds need stock rules",
        );
    }
    if rules.aux.is_some() || rules.redeal.is_some() {
        return err_at(
            "/rounds",
            RulesErrorKind::IncompatibleRules,
            "rounds can't be combined with aux or redeal rules",
        );
    }
    if rr.hands.is_empty() || rr.hands.len() > 2 {
        return err_at(
            "/rounds/hands",
            RulesErrorKind::InvalidCount,
            "rounds need one or two hands",
        );
    }
    let crib = find_group(rules, &rr.crib, "/rounds/crib")?;
    let mut hands = Vec::new();
    for (i, n) in rr.hands.iter().enumerate() {
        hands.push(find_group(rules, n, &format!("/rounds/hands/{i}"))?);
    }
    let starter_gi = find_group(rules, &rr.starter, "/rounds/starter")?;
    let discard_gi = find_group(rules, &rr.discard, "/rounds/discard")?;
    let single = |gi: u16| groups[gi as usize].count == 1;
    if !single(starter_gi) {
        return err_at(
            "/rounds/starter",
            RulesErrorKind::InvalidCount,
            "rounds: starter and discard need one pile each",
        );
    }
    if !single(discard_gi) {
        return err_at(
            "/rounds/discard",
            RulesErrorKind::InvalidCount,
            "rounds: starter and discard need one pile each",
        );
    }
    if starter_gi == discard_gi {
        return err_at(
            "/rounds/discard",
            RulesErrorKind::IncompatibleRules,
            "rounds: starter and discard need one pile each",
        );
    }
    let mut all = vec![crib, starter_gi, discard_gi];
    all.extend(&hands);
    let mut seen = all.clone();
    seen.sort_unstable();
    seen.dedup();
    if seen.len() != all.len() {
        return err_at(
            "/rounds",
            RulesErrorKind::IncompatibleRules,
            "rounds: crib, hands, starter and discard must be different groups",
        );
    }
    if all
        .iter()
        .any(|&gi| groups[gi as usize].kind == PileKind::Stock)
    {
        return err_at(
            "/rounds",
            RulesErrorKind::IncompatibleRules,
            "rounds: groups can't be the stock",
        );
    }
    let crib_count = groups[crib as usize].count;
    if rr.crib_down > crib_count {
        return err_at(
            "/rounds/crib_down",
            RulesErrorKind::InvalidCount,
            "rounds: crib_down is more than the crib holds",
        );
    }
    for &h in &hands {
        let n = groups[h as usize].count;
        if rr.hand_size == 0 || rr.hand_size > n {
            return err_at(
                "/rounds/hand_size",
                RulesErrorKind::InvalidCount,
                "rounds: hand_size and keep must fit each hand",
            );
        }
        if rr.keep == 0 || rr.keep > rr.hand_size {
            return err_at(
                "/rounds/keep",
                RulesErrorKind::InvalidCount,
                "rounds: hand_size and keep must fit each hand",
            );
        }
    }
    if hands.len() == 2 {
        if rr.crib_down > 0 {
            return err_at(
                "/rounds/crib_down",
                RulesErrorKind::IncompatibleRules,
                "rounds: a second hand needs next_hand_after inside the crib, and no crib_down",
            );
        }
        if rr.next_hand_after == 0 || rr.next_hand_after >= crib_count {
            return err_at(
                "/rounds/next_hand_after",
                RulesErrorKind::InvalidCount,
                "rounds: a second hand needs next_hand_after inside the crib, and no crib_down",
            );
        }
    }
    for gi in all {
        let g = &mut groups[gi as usize];
        g.symmetric = false;
        g.symmetric_when_no_stock = false;
        g.symmetric_when_no_redeal = false;
    }
    Ok(Rounds {
        crib,
        hands,
        starter: groups[starter_gi as usize].start,
        discard: groups[discard_gi as usize].start,
        crib_down: rr.crib_down,
        hand_size: rr.hand_size,
        keep: rr.keep,
        next_hand_after: rr.next_hand_after,
        points: rr.points.clone(),
    })
}

fn find_group(rules: &Rules, name: &str, path: &str) -> Result<u16, RulesError> {
    rules
        .groups
        .iter()
        .position(|g| g.name == name)
        .map(|i| i as u16)
        .ok_or_else(|| {
            RulesError::at(
                path,
                RulesErrorKind::UnknownGroup,
                format!("no group named {name:?}"),
            )
        })
}

fn resolve_group_mask(rules: &Rules, names: &[String], base_path: &str) -> Result<u64, RulesError> {
    let mut m = 0u64;
    for (i, n) in names.iter().enumerate() {
        m |= 1 << find_group(rules, n, &format!("{base_path}/{i}"))?;
    }
    Ok(m)
}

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

struct CompiledGroups {
    groups: Vec<Group>,
    pile_group: Vec<u16>,
    pile_rules: Vec<PileRules>,
    start: u16,
}

fn compile_groups(rules: &Rules, pack: &CompiledPack) -> Result<CompiledGroups, RulesError> {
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

fn add_hidden_scratch(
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

fn compile_redeal(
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

fn compile_covers(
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

fn compile_stock(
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
                    Some(super::CompiledBonusRedeals {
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
            let mut deal_checks = Vec::new();
            if let Some(cond) = can_deal_cond.clone() {
                deal_checks.push(DealCheck::Cond {
                    cond,
                    stock_group: sg as u16,
                    target_group: target,
                    target_kind: tk,
                    waste_group,
                    stock_pile,
                    waste_pile,
                });
            }
            if sr.skip_empty {
                deal_checks.push(DealCheck::SkipEmpty);
            }
            if sr.first_empty {
                deal_checks.push(DealCheck::FirstEmpty);
            }
            if sr.deal_empty_first {
                deal_checks.push(DealCheck::DealEmptyFirst);
            }
            if sr.skip_built_from.is_some() {
                deal_checks.push(DealCheck::SkipBuiltFrom);
            }
            if sr.skip_run_with_rank.is_some() {
                deal_checks.push(DealCheck::SkipRunWithRank);
            }
            if sr.max_deals.is_some() {
                deal_checks.push(DealCheck::MaxDeals);
            }
            if sr.open_next_on_rank.is_some() {
                deal_checks.push(DealCheck::OpenNextOnRank);
            }
            if sr.fill_grid_holes_then_row || sr.fill_grid_holes_repeat {
                deal_checks.push(DealCheck::FillGridHoles);
            }
            if sr.redeal_redistribute_reverse {
                deal_checks.push(DealCheck::RedealRedistributeReverse);
            }
            if skip_when_same_index_full.is_some() {
                deal_checks.push(DealCheck::SkipWhenSameIndexFull);
            }
            if drop_to_before_deal.is_some() {
                deal_checks.push(DealCheck::DropToBeforeDeal);
            }
            if top_up_group_to.is_some() {
                deal_checks.push(DealCheck::TopUpGroupTo);
            }
            if sweep_to_discard_round1.is_some() {
                deal_checks.push(DealCheck::SweepToDiscardRound1);
            }
            if sweep_group_on_waste.is_some() {
                deal_checks.push(DealCheck::SweepGroupOnWaste);
            }
            if bookend.is_some() {
                deal_checks.push(DealCheck::Bookend);
            }
            if !redeal_from_groups.is_empty() {
                deal_checks.push(DealCheck::RedealFromGroups);
            }
            if sr.fill_empty_or_reshuffle {
                deal_checks.push(DealCheck::FillEmptyOrReshuffle);
            }
            if sr.reshuffle_at_counter.is_some() {
                deal_checks.push(DealCheck::ReshuffleAtCounter);
            }
            if fan_rows.is_some() {
                deal_checks.push(DealCheck::FanRows);
            }
            if sr.wrap_mid_deal {
                deal_checks.push(DealCheck::WrapMidDeal);
            }
            if bonus_redeals.is_some() {
                deal_checks.push(DealCheck::BonusRedeals);
            }
            if auto_for_empty.is_some() {
                deal_checks.push(DealCheck::AutoForEmpty);
            }
            if redeal_switch_to_auto_refill.is_some() {
                deal_checks.push(DealCheck::RedealSwitchToAutoRefill);
            }
            if redeal_bottom_count_from.is_some() {
                deal_checks.push(DealCheck::RedealBottomCountFrom);
            }
            if sr.face_up {
                deal_checks.push(DealCheck::FaceUp);
            }
            if redeals > 0 && tk != PileKind::Waste {
                deal_checks.push(DealCheck::NonWasteRedeals);
            }
            let mut stock_effects = EffectFlags::EMPTY;
            for dc in &deal_checks {
                stock_effects |= dc.effects();
            }
            if sr.auto {
                stock_effects |= SettleEffect::StockAuto.effects();
            }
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
                deal_checks,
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

/// Groups that refill others or are referenced by index (`after_pile` / `final_from_same_index` /
/// `SameIndex` / `Slice`) are read by pile position, so their order matters.
fn mark_positional_sources(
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

fn compile_removals(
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

fn compile_win(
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

fn can_compress_talon(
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

impl Game {
    /// Check and compile rules.
    pub fn new(rules: Rules) -> Result<Game, RulesError> {
        let pack = compile_pack(&rules.pack)?;
        let CompiledGroups {
            mut groups,
            mut pile_group,
            mut pile_rules,
            mut start,
        } = compile_groups(&rules, &pack)?;
        let redeal = compile_redeal(
            &rules,
            &mut groups,
            &mut pile_group,
            &mut pile_rules,
            &mut start,
        )?;
        let sweep_scratch = if rules
            .stock
            .as_ref()
            .is_some_and(|s| s.sweep_group_on_waste.is_some())
        {
            Some(add_hidden_scratch(
                "__sweep",
                "/stock/sweep_group_on_waste",
                &mut groups,
                &mut pile_group,
                &mut pile_rules,
                &mut start,
            )?)
        } else {
            None
        };
        let npiles = start as usize;
        for (gi, g) in rules.groups.iter().enumerate() {
            if let Some(name) = &g.replace_on_drop {
                let dgi = find_group(&rules, name, &format!("/groups/{gi}/replace_on_drop"))?;
                groups[gi].replace_on_drop = Some(groups[dgi as usize].start);
            }
        }
        let (covered_by, has_covers) = compile_covers(&rules, &groups, npiles)?;
        let (stock, stock_pile) = compile_stock(&rules, &mut groups, sweep_scratch)?;
        let mut is_refill_source =
            mark_positional_sources(&mut groups, &pile_rules, stock.as_ref());
        // Any pile whose bottom card is read by `AfterPileBottom` cannot use sink hashing.
        for p in 0..pile_rules.len() {
            if let Some((ref_gi, ref_idx, _)) = pile_rules[p].after_pile_bottom {
                let ref_pile = groups[ref_gi as usize].start + ref_idx;
                pile_rules[ref_pile as usize].sink = false;
            }
        }
        let removal = compile_removals(&rules, &mut groups, &mut is_refill_source)?;
        let win = compile_win(&rules, &groups, &pile_rules)?;
        if let Some(gi) = groups.iter().position(|g| g.swap_on_waste_match.is_some()) {
            if !stock
                .as_ref()
                .is_some_and(|st| st.target_kind == PileKind::Waste)
            {
                return err_at(
                    format!("/groups/{gi}/swap_on_waste_match"),
                    RulesErrorKind::IncompatibleRules,
                    "swap_on_waste_match needs a stock that deals to a waste",
                );
            }
            if let Some(bad_gi) = groups
                .iter()
                .position(|g| g.swap_on_waste_match.is_some() && g.columns.is_none())
            {
                return err_at(
                    format!("/groups/{bad_gi}/swap_on_waste_match"),
                    RulesErrorKind::IncompatibleRules,
                    "swap_on_waste_match needs a grid layout",
                );
            }
        }
        if let Win::PilesBuilt {
            group,
            pile: Some(_),
            ..
        }
        | Win::TargetCard { group, .. } = &win
        {
            let gi = *group as usize;
            groups[gi].symmetric = false;
            groups[gi].symmetric_when_no_stock = false;
            groups[gi].symmetric_when_no_redeal = false;
            is_refill_source[gi] = true;
        }

        let waste = groups
            .iter()
            .find(|g| g.kind == PileKind::Waste)
            .map(|g| g.start);
        let latch_group = match &rules.latch_group {
            None => None,
            Some(n) => Some(find_group(&rules, n, "/latch_group")?),
        };
        let choose_base = match &rules.choose_base {
            None => None,
            Some(cb) => Some(CompiledChooseBase {
                from_group: find_group(&rules, &cb.from, "/choose_base/from")?,
                also_from_group: match &cb.also_from {
                    None => None,
                    Some(n) => Some(find_group(&rules, n, "/choose_base/also_from")?),
                },
                refill_from_stock: cb.refill_from_stock,
                deal_waste: cb.deal_waste,
                free_moves: cb.free_moves,
                lock_mask: {
                    let mut m = 0u64;
                    for (i, n) in cb.lock_until_base.iter().enumerate() {
                        m |= 1u64
                            << find_group(&rules, n, &format!("/choose_base/lock_until_base/{i}"))?;
                    }
                    m
                },
            }),
        };
        let extract = match &rules.extract_second {
            None => None,
            Some(ex) => {
                let from = find_group(&rules, &ex.from, "/extract_second/from")?;
                let mut to = Vec::new();
                for (i, n) in ex.to.iter().enumerate() {
                    to.push(find_group(&rules, n, &format!("/extract_second/to/{i}"))?);
                }
                if to.is_empty() {
                    return err_at(
                        "/extract_second/to",
                        RulesErrorKind::InvalidCount,
                        "extract_second needs destination groups",
                    );
                }
                for &gi in to.iter().chain([&from]) {
                    let g = &mut groups[gi as usize];
                    g.symmetric = false;
                    g.symmetric_when_no_stock = false;
                    g.symmetric_when_no_redeal = false;
                }
                Some((from, to))
            }
        };
        let rounds = match &rules.rounds {
            None => None,
            Some(rr) => Some(compile_rounds(&rules, &mut groups, rr, stock_pile)?),
        };
        let aux = super::counters::compile_aux(&rules)?;
        let aux_initial = rules.aux.as_ref().map_or([0, 0], |a| a.initial);
        if aux.as_ref().is_some_and(|a| a.positional) {
            for g in &mut groups {
                g.symmetric = false;
                g.symmetric_when_no_stock = false;
                g.symmetric_when_no_redeal = false;
            }
        }
        let mut effects = EffectFlags::EMPTY;
        for g in &groups {
            effects |= g.effects;
        }
        if let Some(st) = &stock {
            effects |= st.effects;
        }
        if redeal.is_some() {
            effects |= DealCheck::TableauRedeal.effects();
        }
        if !rules.safe_autoplay {
            effects |= GlobalEffect::SafeAutoplayDisabled.effects();
        }
        if rules.pack.jokers > 0 {
            effects |= GlobalEffect::HasJokers.effects();
        }
        if aux.is_some() {
            effects |= GlobalEffect::HasAux.effects();
        }
        if rounds.is_some() {
            effects |= GlobalEffect::HasRounds.effects();
        }
        if extract.is_some() {
            effects |= GlobalEffect::HasExtractSecond.effects();
        }
        if rules.score.is_some() {
            effects |= GlobalEffect::HasScore.effects();
        }
        if matches!(rules.win, WinRule::TargetCard { .. }) {
            effects |= GlobalEffect::TargetCardWin.effects();
        }
        let compress_talon = can_compress_talon(
            &stock,
            waste,
            &groups,
            &pile_group,
            &pile_rules,
            &removal,
            effects,
        );
        let simple_settle = !groups.iter().any(|g| g.needs_settle())
            && !stock
                .as_ref()
                .is_some_and(|st| st.auto || st.redeal_switch_to_auto_refill.is_some());
        let any_secondary_stock = groups.iter().any(|g| g.secondary_stock.is_some());
        let copies = rules.pack.copies;
        let jokers = rules.pack.jokers;
        let mut game = Game {
            rules,
            groups,
            pile_group,
            pile_rules,
            covered_by,
            has_covers,
            stock,
            stock_pile,
            redeal,
            removal,
            win,
            row_win_fits: None,
            rank_idx: pack.rank_idx,
            nranks: pack.nranks,
            copies,
            total_cards: pack.total_cards,
            jokers,
            in_pack: pack.in_pack,
            rank_faces: pack.rank_faces,
            suit_faces: pack.suit_faces,
            dependents: vec![Vec::new(); FACES],
            any_autoplay: false,
            compress_talon,
            simple_talon_filter: false,
            free_draw1_talon: false,
            simple_settle,
            movable_piles: Vec::new(),
            pick_piles: Vec::new(),
            targets_for_group: Vec::new(),
            has_supermove: false,
            pile_sym_class: vec![u16::MAX; npiles],
            num_sym_classes: 0,
            force_lower_of_suit: false,
            waste,
            choose_base,
            latch_group,
            any_secondary_stock,
            hooks: None,
            score: None,
            aux,
            aux_initial,
            extract,
            rounds,
            effects,
        };
        game.score = game.compile_score()?;
        if let Some(sc) = &game.score {
            // Every card of a scored pile counts, not just its top; and a foundation play can
            // take a card some line wanted.
            for p in game.groups[sc.group as usize].piles() {
                game.pile_rules[p as usize].sink = false;
            }
            for r in &mut game.pile_rules {
                r.autoplay = false;
            }
        }

        // A fan deal moves cards in and out of its piles, so every card of them matters.
        if let Some(st) = &game.stock {
            if let Some(rows) = st.fan_rows {
                for gi in [rows, st.target] {
                    for p in game.groups[gi as usize].piles() {
                        game.pile_rules[p as usize].sink = false;
                    }
                }
            }
        }

        game.compile_fits();
        game.compile_autoplay_and_dependents();
        game.compile_sym_classes(&is_refill_source);
        game.compile_move_gen_tables();

        // Validate the deal by dealing once.
        game.try_deal(0)?;
        Ok(game)
    }

    fn compile_fits(&mut self) {
        for p in 0..self.pile_rules.len() {
            let mut t = [0u64; FACES];
            let pr = &self.pile_rules[p];
            let excluded = self.groups[self.pile_group[p] as usize].exclude_suit;
            for (u, row) in t.iter_mut().enumerate() {
                if u < JOKER as usize && excluded == Some(Card::from_face(u as u8).suit()) {
                    continue;
                }
                for o in 0..FACES {
                    if pr.admits >> o & 1 != 0
                        && self.fits(
                            &pr.build,
                            Card::from_face(u as u8),
                            Card::from_face(o as u8),
                        )
                    {
                        *row |= 1 << o;
                    }
                }
            }
            self.pile_rules[p].fits = t;
        }
        for gi in 0..self.groups.len() {
            let builds = self
                .rules
                .groups
                .get(gi)
                .map_or_else(Vec::new, |g| g.move_runs_by.clone());
            let mut tables = Vec::new();
            for b in &builds {
                let mut t = [0u64; FACES];
                for (u, row) in t.iter_mut().enumerate().take(JOKER as usize) {
                    for o in 0..JOKER as usize {
                        if self.fits(b, Card::from_face(u as u8), Card::from_face(o as u8)) {
                            *row |= 1 << o;
                        }
                    }
                }
                tables.push(t);
            }
            self.groups[gi].move_fits = tables;
        }
        let win_build = match &self.rules.win {
            WinRule::RowsBuilt { build, .. } => Some(build),
            WinRule::PilesBuilt { build: Some(b), .. } => Some(b),
            _ => None,
        };
        if let Some(b) = win_build {
            let mut t = [0u64; FACES];
            for (u, row) in t.iter_mut().enumerate() {
                for o in 0..FACES {
                    if self.fits(b, Card::from_face(u as u8), Card::from_face(o as u8)) {
                        *row |= 1 << o;
                    }
                }
            }
            self.row_win_fits = Some(t);
        }
    }

    fn compile_autoplay_and_dependents(&mut self) {
        // Disable autoplay on any foundation pile that can compete for the same faces with
        // another foundation pile having a different build/empty/admits rule (e.g. an Up and a
        // Down foundation of the same suit whose reachable rank sets overlap).
        let foundation_reachable = |p: usize| -> u64 {
            let pr = &self.pile_rules[p];
            if pr.max_accept == 0 || pr.max_cards == 0 {
                return 0;
            }
            let real = pr.admits & REAL_FACES;
            let start_mask = match &pr.empty {
                EmptyRule::None => 0,
                EmptyRule::Any
                | EmptyRule::DealtBase
                | EmptyRule::DealtBaseOffset(_)
                | EmptyRule::SameBase => {
                    return real;
                }
                EmptyRule::Rank(r) => real & self.rank_faces[*r as usize],
                EmptyRule::Ranks(rs) => rs
                    .iter()
                    .fold(0u64, |m, &r| m | (real & self.rank_faces[r as usize])),
                EmptyRule::ExceptRanks(rs) => {
                    let excluded = rs
                        .iter()
                        .fold(0u64, |m, &r| m | self.rank_faces[r as usize]);
                    real & !excluded
                }
                EmptyRule::AfterLeft { .. }
                | EmptyRule::AfterNeighbor { .. }
                | EmptyRule::AfterRing { .. }
                | EmptyRule::AfterPile { .. }
                | EmptyRule::AfterPileBottom { .. } => return real,
            };
            let mut cur = start_mask;
            if let Some(es) = pr.empty_suit {
                cur &= self.suit_faces[es as usize];
            }
            let mut seen = cur;
            let steps = (pr.max_cards as usize)
                .saturating_sub(1)
                .min(self.nranks as usize);
            for _ in 0..steps {
                let mut next = 0u64;
                let mut m = cur;
                while m != 0 {
                    let f = m.trailing_zeros() as usize;
                    next |= pr.fits[f] & REAL_FACES;
                    m &= m - 1;
                }
                cur = next & !seen;
                seen |= next;
                if cur == 0 {
                    break;
                }
            }
            seen
        };
        let found_piles: Vec<usize> = (0..self.num_piles())
            .filter(|&p| self.pile_kind(p as u16) == PileKind::Foundation)
            .collect();
        let found_reach: Vec<u64> = found_piles
            .iter()
            .map(|&p| foundation_reachable(p))
            .collect();
        if self.effects.contains(EffectFlags::DISABLES_SAFE_AUTOPLAY) {
            for r in &mut self.pile_rules {
                r.autoplay = false;
            }
        }
        for (i, &p) in found_piles.iter().enumerate() {
            let gi = self.pile_group[p];
            if self
                .groups
                .iter()
                .any(|gr| gr.face_down_while_same_index_non_empty == Some(gi))
            {
                self.pile_rules[p].autoplay = false;
            }
            let rp = found_reach[i];
            let conflicts = found_piles.iter().enumerate().any(|(j, &q)| {
                i != j
                    && (rp & found_reach[j]) != 0
                    && !self.pile_rules[p].same_foundation_policy(&self.pile_rules[q])
            });
            if conflicts {
                self.pile_rules[p].competing_foundation = true;
                self.pile_rules[p].autoplay = false;
            }
        }

        // Which faces can be built on which, outside foundations: used to decide when playing
        // a card to a foundation can never hurt. Unrestricted dump piles (any card on any card,
        // empty accepts any, no card cap) never create a reason to hold a card off a foundation.
        let mut all_real_in_pack = 0u64;
        for (f, &present) in self.in_pack.iter().enumerate().take(JOKER as usize) {
            if present {
                all_real_in_pack |= 1 << f;
            }
        }
        let is_dump_pile: Vec<bool> = (0..self.num_piles())
            .map(|p| {
                let pr = &self.pile_rules[p];
                let gr = &self.groups[self.pile_group[p] as usize];
                pr.build.by == BuildBy::Any
                    && pr.build.dir == Dir::Any
                    && pr.build.blocked_ranks.is_empty()
                    && pr.build.gap_ranks.is_empty()
                    && pr.build.extra_pairs.is_empty()
                    && pr.build.extra_over.is_empty()
                    && pr.build.not_over.is_empty()
                    && pr.empty == EmptyRule::Any
                    && pr.empty_suit.is_none()
                    && pr.max_cards == u16::MAX
                    && pr.empty_max_accept >= pr.max_accept
                    && pr.non_empty_max_accept >= pr.max_accept
                    && gr.can_accept_cond.is_none()
                    && gr.can_empty_accept_cond.is_none()
                    && !gr.requires_rank_on_prev
                    && gr.staged_empty.is_none()
                    && gr.even_segments.is_none()
                    && !gr.accept_any_on_single
                    && gr.empty_match_suit_of.is_none()
                    && !pr.wild_permissive
                    && pr.min_accept <= 1
                    && gr.from_pile_map.is_none()
                    && gr.from_pile_sets.is_none()
                    && gr.flush_at_len.is_none()
                    && !gr.match_depth_suit
                    && !gr.match_longest_rank
                    && gr.max_same_rank.is_none()
                    && gr.sum_limit.is_none()
                    && (pr.admits & all_real_in_pack) == all_real_in_pack
            })
            .collect();
        self.any_autoplay = self.pile_rules.iter().any(|r| r.autoplay);
        for f in 0..FACES {
            for o in 0..FACES {
                if !self.in_pack[f] || !self.in_pack[o] {
                    continue;
                }
                let dep = (0..self.num_piles()).any(|p| {
                    self.pile_kind(p as u16) != PileKind::Foundation
                        && !is_dump_pile[p]
                        && self.pile_rules[p].fits[f] >> o & 1 != 0
                });
                if dep {
                    self.dependents[f].push(o as u8);
                }
            }
        }
    }

    /// Equivalence-class symmetry for groups that are non-uniform only because of per-pile
    /// overrides (e.g. foundations with both up and down sub-sets, or paired suit piles).
    fn compile_sym_classes(&mut self, is_refill_source: &[bool]) {
        let mut next_sym_class = 0u16;
        for gi in 0..self.groups.len() {
            let gr = &self.groups[gi];
            if gr.symmetric
                || gr.symmetric_when_no_stock
                || gr.symmetric_when_no_redeal
                || gr.count <= 1
                || gr.hidden
                || gr.columns.is_some()
                || gr.has_positional_rules()
                || matches!(
                    self.pile_rules[gr.start as usize].empty,
                    EmptyRule::AfterRing { .. }
                )
                || is_refill_source[gi]
                || self
                    .redeal
                    .as_ref()
                    .is_some_and(|rd| rd.group as usize == gi || rd.refill == Some(gi as u16))
                || self.stock.as_ref().is_some_and(|st| {
                    (st.target as usize == gi
                        && st.target_kind != PileKind::Waste
                        && st.target_kind != PileKind::Foundation)
                        || st.final_to == Some(gi as u16)
                        || st.skip_when_same_index_full == Some(gi as u16)
                        || st.drop_to_before_deal == Some(gi as u16)
                        || st.redeal_from_groups.contains(&(gi as u16))
                        || st.bookend == Some(gi as u16)
                        || st.top_up_group_to.is_some_and(|(t, _)| t as usize == gi)
                        || st.redeal_switch_to_auto_refill == Some(gi as u16)
                        || st.sweep_to_discard_round1 == Some(gi as u16)
                        || st.sweep_group_on_waste == Some(gi as u16)
                        || st.fan_rows == Some(gi as u16)
                        || st
                            .bonus_redeals
                            .as_ref()
                            .is_some_and(|br| br.groups.contains(&(gi as u16)))
                })
                || gr.piles().any(|p| !self.covered_by[p as usize].is_empty())
            {
                continue;
            }
            let mut classes: Vec<Vec<u16>> = Vec::new();
            for p in gr.piles() {
                if let Some(cls) = classes.iter_mut().find(|c| {
                    self.pile_rules[c[0] as usize].same_policy(&self.pile_rules[p as usize])
                }) {
                    cls.push(p);
                } else {
                    classes.push(vec![p]);
                }
            }
            if classes.iter().any(|c| c.len() > 1) {
                for cls in &classes {
                    if cls.len() > 1 && (next_sym_class as usize) < 64 {
                        for &p in cls {
                            self.pile_sym_class[p as usize] = next_sym_class;
                        }
                        next_sym_class += 1;
                    }
                }
                self.groups[gi].sym_classes = classes;
            }
        }
        self.num_sym_classes = next_sym_class as usize;
    }

    fn compile_move_gen_tables(&mut self) {
        // `RemovalKind::LowerOfSuit` is soundly forced when nothing can build on non-foundation
        // piles, there is only one removal rule, no redeal/jokers/score, and emptying a pile
        // cannot block or alter a stock deal or trigger a refill/compaction.
        self.force_lower_of_suit = !self.effects.contains(EffectFlags::DISABLES_SAFE_AUTOPLAY)
            && self.score.is_none()
            && self.removal.len() == 1
            && matches!(self.removal[0].kind, RemovalKind::LowerOfSuit)
            && self
                .stock
                .as_ref()
                .is_none_or(|st| st.redeal_from_groups.is_empty())
            && self.groups.iter().all(|gr| {
                gr.kind == PileKind::Foundation
                    || (!gr.needs_settle()
                        && gr
                            .piles()
                            .all(|p| self.pile_rules[p as usize].build.by == BuildBy::None))
            });

        // Precompute movable sources and valid target piles per source group for fast move-gen.
        self.has_supermove = self
            .pile_rules
            .iter()
            .any(|r| r.moves == MoveUnit::Supermove);
        self.pick_piles = (0..self.num_piles() as u16)
            .filter(|&p| self.pile_rules[p as usize].moves == MoveUnit::AnySingle)
            .collect();
        self.movable_piles = (0..self.num_piles() as u16)
            .filter(|&p| self.pile_rules[p as usize].moves != MoveUnit::None)
            .collect();
        let ngroups = self.groups.len();
        let npiles = self.num_piles() as u16;
        self.targets_for_group = (0..ngroups)
            .map(|fg| {
                let from_kind = self.groups[fg].kind;
                (0..npiles)
                    .filter(|&to| {
                        let tgi = self.pile_group[to as usize] as usize;
                        let tg = &self.groups[tgi];
                        let tr = &self.pile_rules[to as usize];
                        let allowed_from = tg.accepts_from
                            | tg.empty_accepts_from
                            | tg.unrestricted_from
                            | tg.final_from_same_index.map_or(0, |r| 1u64 << r);
                        if (tg.kind == PileKind::Stock
                            && tr.empty == EmptyRule::None
                            && tr.build.by == BuildBy::None)
                            || allowed_from & (1 << fg) == 0
                        {
                            return false;
                        }
                        if from_kind == PileKind::Foundation && tg.kind == PileKind::Foundation {
                            return false;
                        }
                        if tg.reach.is_some() && tgi != fg {
                            return false;
                        }
                        tr.complete_runs
                            || !tg.rank_sequence.is_empty()
                            || !tg.push_off_to.is_empty()
                            || tg.unrestricted_from & (1 << fg) != 0
                            || tg.accept_any_on_single
                            || ((tr.wild_permissive || tr.joker_anywhere) && self.jokers > 0)
                            || tr.empty != EmptyRule::None
                            || tr.build.by != BuildBy::None
                    })
                    .collect()
            })
            .collect();
        let any_swap = self
            .groups
            .iter()
            .any(|g| g.swap_bases.is_some() || g.swap_on_waste_match.is_some());
        let game_simple_movable = self.choose_base.is_none() && self.hooks.is_none();
        let game_simple_accept = self.hooks.is_none()
            && self.jokers == 0
            && self.aux.is_none()
            && self.choose_base.is_none()
            && self.rounds.is_none()
            && !self.has_covers
            && !any_swap;
        for g in &mut self.groups {
            g.simple_movable = game_simple_movable
                && g.can_leave_cond.is_none()
                && !g.move_face_down_top
                && g.move_from_frontier.is_none()
                && !g.freeze_when_built;
            g.simple_accept = game_simple_accept
                && g.kind != PileKind::Stock
                && g.can_accept_cond.is_none()
                && g.can_empty_accept_cond.is_none()
                && g.sum_limit.is_none()
                && g.unrestricted_from == 0
                && g.final_from_same_index.is_none()
                && g.reach.is_none()
                && g.first_round_bans.is_empty()
                && !g.run_must_fit_build
                && !g.accept_whole_from_group
                && !g.grid_bottom_open
                && g.one_way_split.is_none()
                && g.staging.is_none()
                && !g.require_valid_base
                && !g.no_build_single_while_stock
                && g.replace_on_drop.is_none()
                && g.push_off_to.is_empty()
                && g.from_pile_map.is_none()
                && g.from_pile_sets.is_none()
                && g.tiered_set.is_none()
                && !g.accept_on_face_down
                && !g.accept_any_on_single
                && g.repeat_rank.is_none()
                && g.rank_sequence.is_empty()
                && !g.lock_build_dir
                && !g.lock_pile_dir
                && g.empty_match_suit_of.is_none()
                && g.staged_empty.is_none()
                && g.even_segments.is_none()
                && g.max_same_rank.is_none()
                && !g.requires_rank_on_prev
                && !g.match_longest_rank
                && !g.match_depth_suit;
        }
        self.simple_talon_filter = self.compress_talon
            && self.simple_settle
            && self.hooks.is_none()
            && self.jokers == 0
            && self.removal.is_empty()
            && !self.any_secondary_stock
            && self.extract.is_none()
            && self.pick_piles.is_empty()
            && self.aux.is_none()
            && self.choose_base.is_none()
            && self.rounds.is_none()
            && self.stock.as_ref().is_some_and(|st| {
                st.drop_to_before_deal.is_none()
                    && st.final_to.is_none()
                    && st.final_split_to.is_none()
                    && st.final_also_to.is_none()
                    && st.redeal_from_groups.is_empty()
                    && !st.redeal_waste_onto_group
                    && st.bookend.is_none()
                    && st.sweep_to_discard_round1.is_none()
                    && st.sweep_group_on_waste.is_none()
                    && st.deal_after_play_to.is_none()
                    && st.redeal_bottom_count_from.is_none()
                    && !st.fill_empty_or_reshuffle
                    && st.fan_rows.is_none()
                    && st.divert_ranks.is_empty()
            })
            && self.waste.is_some_and(|w| {
                let wgi = self.pile_group[w as usize] as usize;
                self.groups[wgi].simple_movable
                    && self.targets_for_group[wgi].iter().all(|&to| {
                        let tgi = self.pile_group[to as usize] as usize;
                        self.groups[tgi].simple_accept
                            && !self.pile_rules[to as usize].complete_runs
                    })
            });
        let never_accepts = |p: usize| -> bool {
            let pr = &self.pile_rules[p];
            let gr = &self.groups[self.pile_group[p] as usize];
            pr.build.by == BuildBy::None
                && pr.empty == EmptyRule::None
                && !pr.complete_runs
                && gr.unrestricted_from == 0
                && gr.rank_sequence.is_empty()
                && !gr.accept_any_on_single
                && gr.swap_bases.is_none()
                && gr.push_off_to.is_empty()
                && gr.final_from_same_index.is_none()
        };
        self.free_draw1_talon = self.compress_talon
            && self.score.is_none()
            && self.redeal.is_none()
            && self.stock.as_ref().is_some_and(|st| {
                st.redeals == u32::MAX
                    && st.count == 1
                    && st.count_per_round.is_empty()
                    && st.max_deals.is_none()
                    && st.can_deal_cond.is_none()
                    && !st.skip_empty
                    && !st.first_empty
                    && !st.redeal_gather_only
                    && !st.redeal_shuffle
                    && !st.redeal_deal_all_alternating
                    && !st.redeal_flip_stock
                    && !st.redeal_reverse
                    && never_accepts(st.pile as usize)
            })
            && self.waste.is_some_and(|w| {
                self.pile_rules[w as usize].moves == MoveUnit::Top && never_accepts(w as usize)
            });
    }

    /// Compile rules with [`crate::hooks::Hooks`] for the parts data can't say.
    pub fn with_hooks(
        rules: Rules,
        hooks: std::sync::Arc<dyn crate::hooks::Hooks>,
    ) -> Result<Game, RulesError> {
        let mut g = Game::new(rules)?;
        if !hooks.keeps_pruning_sound() {
            for gr in &mut g.groups {
                gr.symmetric = false;
                gr.symmetric_when_no_stock = false;
                gr.symmetric_when_no_redeal = false;
                gr.sym_classes.clear();
            }
            g.pile_sym_class.fill(u16::MAX);
            g.num_sym_classes = 0;
            for r in &mut g.pile_rules {
                r.autoplay = false;
            }
            g.any_autoplay = false;
            g.force_lower_of_suit = false;
            g.compress_talon = false;
            if let Some(sc) = &mut g.score {
                sc.symmetric = false;
                sc.pool = crate::score::Pool::Unbounded;
            }
        }
        g.hooks = Some(hooks);
        g.simple_settle = false;
        g.simple_talon_filter = false;
        g.free_draw1_talon = false;
        for gr in &mut g.groups {
            gr.simple_movable = false;
            gr.simple_accept = false;
        }
        // Re-validate: hooks may change what the opening position does.
        g.try_deal(0)?;
        Ok(g)
    }

    fn compile_score(&self) -> Result<Option<crate::score::Score>, RulesError> {
        use crate::score::{points_order, points_table, HandScoring, Pool, Score, StarterBound};
        let Some(sr) = &self.rules.score else {
            return Ok(None);
        };
        let rules = &self.rules;
        let find = |n: &str, path: &str| {
            self.groups
                .iter()
                .position(|g| !g.hidden && g.name == n)
                .map(|i| i as u16)
                .ok_or_else(|| {
                    RulesError::at(
                        path,
                        RulesErrorKind::UnknownGroup,
                        format!("no group named {n:?}"),
                    )
                })
        };
        let gi = find(&sr.group, "/score/group")?;
        let g = &self.groups[gi as usize];
        let Some(columns) = g.columns else {
            return err_at(
                "/score/group",
                RulesErrorKind::IncompatibleRules,
                format!("score: {:?} needs a grid layout", sr.group),
            );
        };
        let rows = g.count / columns;
        let mut lines = Vec::new();
        for r in 0..rows {
            lines.push((0..columns).map(|c| g.start + r * columns + c).collect());
        }
        for c in 0..columns {
            lines.push((0..rows).map(|r| g.start + r * columns + c).collect());
        }
        let bit = 1u64 << gi;
        let leaves = g
            .piles()
            .any(|p| self.pile_rules[p as usize].moves != MoveUnit::None)
            || self.removal.iter().any(|r| r.from & bit != 0)
            || self.redeal.as_ref().is_some_and(|rd| rd.group == gi)
            || g.compact
            || self.stock.as_ref().is_some_and(|st| st.target == gi);
        let pool = if leaves {
            Pool::Unbounded
        } else {
            match (&self.stock, self.waste) {
                (Some(st), Some(w))
                    if st.target_kind == PileKind::Waste
                        && st.count == 1
                        && st.only_when_target_empty
                        && st.redeals == 0
                        && g.accepts_from == 1 << self.pile_group[w as usize]
                        && self
                            .removal
                            .iter()
                            .all(|r| r.from >> self.pile_group[w as usize] & 1 == 0)
                        && self.groups.iter().enumerate().all(|(j, o)| {
                            let wg = self.pile_group[w as usize] as usize;
                            let sg = self.pile_group[st.pile as usize] as usize;
                            j == gi as usize
                                || j == wg
                                || j == sg
                                || (o.accepts_from >> wg & 1 == 0
                                    && !o
                                        .refill_from
                                        .iter()
                                        .any(|&r| r as usize == wg || r as usize == sg))
                        }) =>
                {
                    Pool::NextFromStock {
                        stock: st.pile,
                        waste: w,
                    }
                }
                _ => Pool::Outside,
            }
        };
        let rg = &rules.groups[gi as usize];
        let symmetric = rg.piles.is_empty()
            && !matches!(
                self.pile_rules[g.start as usize].empty,
                EmptyRule::AfterLeft { .. }
                    | EmptyRule::AfterNeighbor { .. }
                    | EmptyRule::AfterRing { .. }
                    | EmptyRule::AfterPileBottom { .. }
            )
            && !g.has_positional_rules()
            && g.refill_from.is_empty()
            && !self.groups.iter().any(|o| o.refill_from.contains(&gi))
            && self.removal.iter().all(|r| r.from & bit == 0)
            && self.redeal.as_ref().is_none_or(|rd| rd.group != gi)
            && self.stock.as_ref().is_none_or(|st| st.target != gi)
            && !matches!(self.win, Win::Rows(wg, ..) | Win::RingRuns(wg, ..) if wg == gi);
        let hands = match &sr.hands {
            crate::rules::Hands::Poker(table) => {
                let points = points_table(&table.points());
                let monotone = points.windows(2).all(|w| w[0] <= w[1]);
                if !monotone && self.jokers > 2 {
                    return err_at(
                        "/score/hands",
                        RulesErrorKind::IncompatibleRules,
                        "score: non-monotone poker scoring supports at most 2 jokers",
                    );
                }
                HandScoring::Poker {
                    order: points_order(&points),
                    monotone,
                    points,
                }
            }
            crate::rules::Hands::Cribbage(cr) => {
                if self.jokers > 2 {
                    return err_at(
                        "/score/hands",
                        RulesErrorKind::IncompatibleRules,
                        "score: cribbage scoring supports at most 2 jokers",
                    );
                }
                let starter = match &cr.starter {
                    None => None,
                    Some(n) => {
                        let si = find(n, "/score/hands/cribbage/starter")?;
                        if si == gi {
                            return err_at(
                                "/score/hands/cribbage/starter",
                                RulesErrorKind::IncompatibleRules,
                                "score: the starter can't come from the scored grid",
                            );
                        }
                        Some(self.groups[si as usize].start)
                    }
                };
                let starter_bound = match starter {
                    None => StarterBound::None,
                    Some(p) if matches!(pool, Pool::NextFromStock { waste, .. } if waste == p) => {
                        StarterBound::NextInSequence
                    }
                    Some(p) if self.frozen(p) => StarterBound::Fixed(p),
                    Some(_) => StarterBound::Unknown,
                };
                HandScoring::Cribbage {
                    // A joker can be a fifth card of a rank.
                    best: std::sync::Arc::new(crate::score::best_rank_points(
                        &cr.points,
                        if self.jokers > 0 {
                            u8::MAX
                        } else {
                            self.copies.saturating_mul(rules.pack.suits.len() as u8)
                        },
                    )),
                    points: cr.points.clone(),
                    starter,
                    starter_bound,
                }
            }
        };
        Ok(Some(Score {
            group: gi,
            lines,
            hands,
            pool,
            symmetric,
            rows,
            columns,
        }))
    }

    /// Nothing ever enters or leaves this pile: no move, deal, refill, redeal or removal.
    fn frozen(&self, p: u16) -> bool {
        let gi = self.pile_group[p as usize];
        let g = &self.groups[gi as usize];
        let r = self.rule(p);
        let takes = r.max_accept > 0
            && (r.build.by != BuildBy::None || r.empty != EmptyRule::None)
            && g.accepts_from != 0;
        r.moves == MoveUnit::None
            && !takes
            && !g.compact
            && g.kind != PileKind::Stock
            && self.stock.as_ref().is_none_or(|st| st.target != gi)
            && self.redeal.as_ref().is_none_or(|rd| rd.group != gi)
            && !self.groups.iter().any(|o| o.refill_from.contains(&gi))
            && g.refill_from.is_empty()
            && self
                .removal
                .iter()
                .all(|rm| rm.from >> gi & 1 == 0 && rm.to != p)
    }
}

/// Resolve a non-empty list of group-local pile indices into global pile indices.
fn resolve_group_piles(
    group: &Group,
    indices: &[u16],
    ctx: &str,
    path: &str,
) -> Result<Vec<u16>, RulesError> {
    if indices.is_empty() {
        return err_at(
            path,
            RulesErrorKind::InvalidCount,
            format!("{ctx} must not be empty"),
        );
    }
    let mut out = Vec::with_capacity(indices.len());
    for (idx, &i) in indices.iter().enumerate() {
        if i >= group.count {
            return err_at(
                format!("{path}/{idx}"),
                RulesErrorKind::InvalidValue,
                format!("{ctx}: {:?} has no pile {i}", group.name),
            );
        }
        out.push(group.start + i);
    }
    Ok(out)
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

#[cfg(test)]
mod tests {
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
        r.groups[2].can_empty_accept_if =
            Some(Cond::NonEmpty(Target::SameIndex("nonexistent".into())));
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
        r.stock.as_mut().unwrap().can_deal_if =
            Some(Cond::NonEmpty(Target::AllIn("tableau".into())));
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
}
