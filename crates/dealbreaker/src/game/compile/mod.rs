//! Compiling [`Rules`] into lookup tables and validating rule consistency.

mod groups;
mod stock;
mod tables;
#[cfg(test)]
mod tests;
mod win;

use crate::card::{Card, FACES, JOKER};
use crate::rules::*;

use super::ir::{DealCheck, EffectFlags, GlobalEffect};
use super::{err_at, CompiledChooseBase, Game, Group, Rounds, RulesError, RulesErrorKind, Win};

use groups::{compile_groups, mark_positional_sources, CompiledGroups};
use stock::{add_hidden_scratch, can_compress_talon, compile_redeal, compile_stock};
use win::{compile_covers, compile_removals, compile_win};

pub(super) const MAX_PILES: u16 = 1024;

pub(super) fn validate_rank(path: &str, ctx: &str, r: u8) -> Result<(), RulesError> {
    if !(1..=13).contains(&r) {
        return err_at(
            path,
            RulesErrorKind::InvalidValue,
            format!("{ctx}: rank {r} is not 1..=13"),
        );
    }
    Ok(())
}

pub(super) fn check_refill_cycles(groups: &[Group]) -> Result<(), RulesError> {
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

pub(super) fn check_push_off_cycles(groups: &[Group]) -> Result<(), RulesError> {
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

pub(super) struct CompiledPack {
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

pub(super) fn find_group(rules: &Rules, name: &str, path: &str) -> Result<u16, RulesError> {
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

pub(super) fn resolve_group_mask(
    rules: &Rules,
    names: &[String],
    base_path: &str,
) -> Result<u64, RulesError> {
    let mut m = 0u64;
    for (i, n) in names.iter().enumerate() {
        m |= 1 << find_group(rules, n, &format!("{base_path}/{i}"))?;
    }
    Ok(m)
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
            suit_agnostic: false,
            suit_agnostic_req_nonempty: Vec::new(),
            single_found_either: None,
            dump_found_deadlock: None,
            uniform_any_found_dir: None,
            pairs_sum_deadlock: None,
            dual_found_fixed_tab: None,
            deadlock_config: None,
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
        g.suit_agnostic = false;
        g.suit_agnostic_req_nonempty.clear();
        g.single_found_either = None;
        g.dump_found_deadlock = None;
        g.uniform_any_found_dir = None;
        g.pairs_sum_deadlock = None;
        for gr in &mut g.groups {
            gr.row_symmetric = false;
        }
        g.dual_found_fixed_tab = None;
        g.deadlock_config = None;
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
pub(super) fn resolve_group_piles(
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
