//! Card relations, legal move generation, and move legality checks.

mod generation;
mod placement;
mod removal;

use crate::card::{Card, REAL_FACES};
use crate::rules::{Build, BuildBy, Dir, Frontier, MoveUnit};

use super::ir::{eval_cond, LeaveCheck};
use super::{Action, Game, Move, PileRules, State};

/// Is `over`'s suit the one after `under`'s in `cycle`?
pub(super) fn follows_in_cycle(
    cycle: &[crate::card::Suit],
    under: crate::card::Suit,
    over: crate::card::Suit,
) -> bool {
    cycle
        .iter()
        .position(|&x| x == under)
        .is_some_and(|i| cycle[(i + 1) % cycle.len()] == over)
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum RunFilter {
    Any,
    SameSuit,
    AltColor,
    SameColor,
}

/// Whether `moves` moves built runs (used for joker run checks).
#[inline]
pub(super) fn is_run_unit(moves: MoveUnit) -> bool {
    matches!(
        moves,
        MoveUnit::Run
            | MoveUnit::SuitRun
            | MoveUnit::AltColorRun
            | MoveUnit::SameColorRun
            | MoveUnit::SuitRunOrSameRank
            | MoveUnit::Supermove
            | MoveUnit::TopOrWhole
    )
}

/// Whether transferring `n` cards (out of `unit` movable from a pile of length `src_len`) is
/// permitted by `moves`. Shared between `gen_actions_with_empty` and `gen_actions_unpruned` so
/// move generation and `is_legal` stay in lockstep.
#[inline]
pub(super) fn move_count_allowed(moves: MoveUnit, n: usize, unit: usize, src_len: usize) -> bool {
    match moves {
        MoveUnit::Whole => n == unit,
        MoveUnit::TopOrWhole => n == 1 || n == src_len,
        _ => true,
    }
}

impl Game {
    // ----- Card relations -------------------------------------------------------------------

    /// Can `over` be placed on `under` under build rule `b`?
    pub(crate) fn fits(&self, b: &Build, under: Card, over: Card) -> bool {
        if b.by == BuildBy::SuitOrSameRank {
            if b.blocked_ranks.contains(&under.rank()) {
                return false;
            }
            if under.rank() == over.rank() {
                return true;
            }
            if under.suit() != over.suit() {
                return false;
            }
        }
        let ok_suit = match b.by {
            BuildBy::None => return false,
            BuildBy::Any => true,
            BuildBy::Suit | BuildBy::SuitOrSameRank => under.suit() == over.suit(),
            BuildBy::Alternate => under.color() != over.color(),
            BuildBy::SameColor => under.color() == over.color(),
            BuildBy::OtherSuit => under.suit() != over.suit(),
            BuildBy::SuitOrRank => under.suit() == over.suit() || under.rank() == over.rank(),
            BuildBy::SuitCycle => follows_in_cycle(&b.suit_cycle, under.suit(), over.suit()),
            BuildBy::SuitChain => {
                let (u, o) = (
                    self.rank_idx[under.rank() as usize] as i16,
                    self.rank_idx[over.rank() as usize] as i16,
                );
                let d = o - u;
                return u != 255
                    && o != 255
                    && ((d == b.step as i16 && under.suit() == over.suit())
                        || (b.wrap
                            && d == b.step as i16 - self.nranks as i16
                            && follows_in_cycle(&b.suit_cycle, under.suit(), over.suit())));
            }
            BuildBy::RankSuitColor => {
                let (u, o) = (
                    self.rank_idx[under.rank() as usize] as i16,
                    self.rank_idx[over.rank() as usize] as i16,
                );
                let n = self.nranks as i16;
                return if u == o {
                    under.color() != over.color()
                } else if under.suit() == over.suit() {
                    (o - u).rem_euclid(n) == 1
                } else {
                    under.color() == over.color() && (u - o).rem_euclid(n) == 1
                };
            }
        };
        if !ok_suit || b.blocked_ranks.contains(&under.rank()) {
            return false;
        }
        if b.not_over.contains(&(under.rank(), over.rank())) {
            return false;
        }
        if b.extra_over.contains(&(under.rank(), over.rank())) {
            return true;
        }
        if b.extra_pairs.iter().any(|&(a, c)| {
            (under.rank() == a && over.rank() == c) || (under.rank() == c && over.rank() == a)
        }) {
            return true;
        }
        let (u, o) = (
            self.rank_idx[under.rank() as usize],
            self.rank_idx[over.rank() as usize],
        );
        if u == 255 || o == 255 {
            return false;
        }
        let n = self.nranks as i16;
        let step = b
            .suit_steps
            .iter()
            .find(|&&(s, _)| s == under.suit())
            .map_or(b.step, |&(_, k)| k) as i16;
        let up = |from: u8, to: u8, to_rank: u8| -> bool {
            let d = to as i16 - from as i16;
            (d == step && !(step == 1 && b.gap_ranks.contains(&to_rank)))
                || (b.wrap && d == step - n)
        };
        let (ur, or) = (under.rank(), over.rank());
        match b.dir {
            Dir::Up => up(u, o, or),
            Dir::UpAny => o > u,
            Dir::Down => up(o, u, ur),
            Dir::DownAny => o < u,
            Dir::DownOrSame => u == o || up(o, u, ur),
            Dir::DoubleUp => o as i16 == (2 * u as i16 + 1) % n,
            Dir::Mirror => o as i16 + u as i16 == n - 1,
            Dir::Either => up(u, o, or) || up(o, u, ur),
            Dir::Same => u == o,
            Dir::Any => true,
        }
    }

    #[inline]
    pub(crate) fn rule(&self, pile: u16) -> &PileRules {
        &self.pile_rules[pile as usize]
    }

    /// The rank `offset` places after `base` in the pack's sequence of ranks, going round.
    pub(crate) fn rank_from(&self, base: u8, offset: i8) -> u8 {
        let n = self.nranks as i16;
        let at = self.rank_idx[base as usize];
        if at == 255 {
            return base;
        }
        let to = (at as i16 + offset as i16).rem_euclid(n);
        self.rules.pack.ranks[to as usize]
    }

    /// Real faces that may be built, under rule `r`, on a card that could be any face in `set`.
    /// With `suit_only`, only cards of the same suit (Spider's runs).
    #[inline]
    pub(crate) fn step_set(&self, r: &PileRules, set: u64, suit_only: bool) -> u64 {
        let mut out = 0u64;
        let mut m = set & REAL_FACES;
        while m != 0 {
            let f = m.trailing_zeros() as usize;
            let mut fit = r.fits[f];
            if suit_only {
                fit &= self.suit_faces[f / 13];
            }
            out |= fit;
            m &= m - 1;
        }
        out & REAL_FACES
    }

    /// Real faces that may be built, under rule `r`, on top of `cards`, where an empty pile
    /// would take `base`. A joker on top stands for any card the cards beneath allow; one on a
    /// face-down card, for any card at all.
    pub(crate) fn accept_set(
        &self,
        r: &PileRules,
        cards: &[Card],
        base: u64,
        suit_only: bool,
    ) -> u64 {
        let Some(&top) = cards.last() else {
            return base;
        };
        if !top.is_face_up() {
            return 0;
        }
        if !top.is_joker() {
            let f = top.face() as usize;
            let mut fit = r.fits[f];
            if suit_only {
                fit &= self.suit_faces[f / 13];
            }
            return fit & REAL_FACES;
        }
        if r.wild_permissive {
            return r.admits & REAL_FACES;
        }
        if !r.wild {
            return 0;
        }
        let k = cards
            .iter()
            .rev()
            .take_while(|c| c.is_joker() && c.is_face_up())
            .count();
        let below = cards.len() - k;
        // What the lowest joker of the top run of jokers can stand for.
        let mut id = if below == 0 {
            base
        } else {
            let c = cards[below - 1];
            if c.is_face_up() {
                self.step_set(r, 1 << c.face(), suit_only)
            } else {
                r.admits & REAL_FACES
            }
        };
        for _ in 1..k {
            id = self.step_set(r, id, suit_only);
        }
        self.step_set(r, id, suit_only)
    }

    /// Every pile covering this one is empty (or, for `GridVertical`, at least one vertical
    /// neighbour is empty or out of bounds).
    #[inline]
    pub(crate) fn available(&self, s: &State, pile: u16) -> bool {
        if !self.has_covers {
            return true;
        }
        let g = self.group_of(pile);
        if g.grid_vertical {
            let cols = g.columns.unwrap_or(g.count);
            let i = pile - g.start;
            let above_blocked = i >= cols && !s.piles[(pile - cols) as usize].is_empty();
            let below_blocked = i + cols < g.count && !s.piles[(pile + cols) as usize].is_empty();
            return !(above_blocked && below_blocked);
        }
        self.covered_by[pile as usize]
            .iter()
            .all(|&c| s.piles[c as usize].is_empty())
    }

    /// How many cards from the top of `pile` form a unit that may move together (0 if none).
    pub(crate) fn movable(&self, s: &State, pile: u16) -> usize {
        let cards = &s.piles[pile as usize];
        let Some(&top) = cards.last() else { return 0 };
        let grp = self.group_of(pile);
        let g = self.rule(pile);
        if grp.simple_movable {
            if !top.is_face_up() {
                return 0;
            }
        } else if !grp.leave_checks.is_empty() {
            let mut move_face_down_top = false;
            for check in &grp.leave_checks {
                match check {
                    LeaveCheck::ChooseBaseLock => {
                        if s.base_rank.is_none() {
                            return 0;
                        }
                    }
                    LeaveCheck::Cond { cond, .. } => {
                        if !eval_cond(cond, s, pile, None, self) {
                            return 0;
                        }
                    }
                    LeaveCheck::MoveFaceDownTop => {
                        move_face_down_top = true;
                    }
                    LeaveCheck::MoveFromFrontier(_) | LeaveCheck::FreezeWhenBuilt => {}
                }
            }
            if !top.is_face_up() {
                return usize::from(move_face_down_top && g.moves != MoveUnit::None);
            }
            if let Some(n) = self.hooks.as_ref().and_then(|h| h.movable(self, s, pile)) {
                return n.min(cards.len());
            }
            for check in &grp.leave_checks {
                match check {
                    LeaveCheck::MoveFromFrontier(fr) => {
                        let mut rest = grp.piles().filter(|&q| !s.piles[q as usize].is_empty());
                        let edge = match fr {
                            Frontier::Last => rest.next_back(),
                            Frontier::First => rest.next(),
                        };
                        if edge != Some(pile) {
                            return 0;
                        }
                    }
                    LeaveCheck::FreezeWhenBuilt => {
                        if cards.len() >= g.max_cards as usize
                            && cards.windows(2).all(|w| self.fits(&g.build, w[0], w[1]))
                        {
                            return 0;
                        }
                    }
                    LeaveCheck::ChooseBaseLock
                    | LeaveCheck::Cond { .. }
                    | LeaveCheck::MoveFaceDownTop => {}
                }
            }
        } else {
            if !top.is_face_up() {
                return 0;
            }
            if let Some(n) = self.hooks.as_ref().and_then(|h| h.movable(self, s, pile)) {
                return n.min(cards.len());
            }
        }
        let n = match g.moves {
            MoveUnit::None => 0,
            MoveUnit::Top | MoveUnit::AnySingle => 1,
            MoveUnit::Whole => {
                if cards.iter().all(|c| c.is_face_up()) {
                    cards.len()
                } else {
                    0
                }
            }
            MoveUnit::AnyFaceUp => cards.iter().rev().take_while(|c| c.is_face_up()).count(),
            MoveUnit::Run if !grp.move_fits.is_empty() => {
                let mut n = 1;
                while n < cards.len() {
                    let (under, over) = (cards[cards.len() - n - 1], cards[cards.len() - n]);
                    if !under.is_face_up()
                        || !grp
                            .move_fits
                            .iter()
                            .any(|t| t[under.face() as usize] >> over.face() & 1 != 0)
                    {
                        break;
                    }
                    n += 1;
                }
                n
            }
            MoveUnit::SuitSequence => {
                let mut n = 1;
                while n < cards.len() {
                    let (under, over) = (cards[cards.len() - n - 1], cards[cards.len() - n]);
                    if !under.is_face_up()
                        || under.suit() != over.suit()
                        || self.rank_idx[under.rank() as usize] == 255
                        || self.rank_idx[under.rank() as usize]
                            != self.rank_idx[over.rank() as usize].wrapping_add(1)
                    {
                        break;
                    }
                    n += 1;
                }
                n
            }
            MoveUnit::SuitRunOrSameRank => {
                let mut n_suit = 1;
                while n_suit < cards.len() {
                    let (under, over) =
                        (cards[cards.len() - n_suit - 1], cards[cards.len() - n_suit]);
                    if !under.is_face_up()
                        || under.suit() != over.suit()
                        || under.rank() == over.rank()
                        || g.fits[under.face() as usize] >> over.face() & 1 == 0
                    {
                        break;
                    }
                    n_suit += 1;
                }
                let mut n_same = 1;
                while n_same < cards.len() {
                    let (under, over) =
                        (cards[cards.len() - n_same - 1], cards[cards.len() - n_same]);
                    if !under.is_face_up() || under.rank() != over.rank() {
                        break;
                    }
                    n_same += 1;
                }
                n_suit.max(n_same)
            }
            MoveUnit::Run
            | MoveUnit::Supermove
            | MoveUnit::SuitRun
            | MoveUnit::AltColorRun
            | MoveUnit::SameColorRun
            | MoveUnit::TopOrWhole
                if self.jokers > 0 =>
            {
                let filter = match g.moves {
                    MoveUnit::SuitRun => RunFilter::SameSuit,
                    MoveUnit::AltColorRun => RunFilter::AltColor,
                    MoveUnit::SameColorRun => RunFilter::SameColor,
                    _ => RunFilter::Any,
                };
                let n = self.movable_run_wild(g, cards, filter);
                if g.moves == MoveUnit::TopOrWhole && n != cards.len() {
                    1
                } else {
                    n
                }
            }
            MoveUnit::Run
            | MoveUnit::Supermove
            | MoveUnit::SuitRun
            | MoveUnit::AltColorRun
            | MoveUnit::SameColorRun
            | MoveUnit::TopOrWhole => {
                let mut n = 1;
                while n < cards.len() {
                    let (under, over) = (cards[cards.len() - n - 1], cards[cards.len() - n]);
                    let extra_ok = match g.moves {
                        MoveUnit::SuitRun => under.suit() == over.suit(),
                        MoveUnit::AltColorRun => under.color() != over.color(),
                        MoveUnit::SameColorRun => under.color() == over.color(),
                        _ => true,
                    };
                    if !under.is_face_up()
                        || g.fits[under.face() as usize] >> over.face() & 1 == 0
                        || !extra_ok
                    {
                        break;
                    }
                    n += 1;
                }
                if g.moves == MoveUnit::TopOrWhole && n != cards.len() {
                    1
                } else {
                    n
                }
            }
        };
        n.min(cards.len().saturating_sub(g.min_cards as usize))
    }

    fn step_set_filtered(&self, r: &PileRules, set: u64, filter: RunFilter) -> u64 {
        let mut out = 0u64;
        let mut m = set & REAL_FACES;
        while m != 0 {
            let f = m.trailing_zeros() as usize;
            let mut fit = r.fits[f];
            match filter {
                RunFilter::Any => {}
                RunFilter::SameSuit => fit &= self.suit_faces[f / 13],
                RunFilter::SameColor => {
                    let s = f / 13;
                    let mask = if s == 0 || s == 3 {
                        self.suit_faces[0] | self.suit_faces[3]
                    } else {
                        self.suit_faces[1] | self.suit_faces[2]
                    };
                    fit &= mask;
                }
                RunFilter::AltColor => {
                    let s = f / 13;
                    let mask = if s == 0 || s == 3 {
                        self.suit_faces[1] | self.suit_faces[2]
                    } else {
                        self.suit_faces[0] | self.suit_faces[3]
                    };
                    fit &= mask;
                }
            }
            out |= fit;
            m &= m - 1;
        }
        out & REAL_FACES
    }

    /// The longest built run on top of `cards` when jokers may be among them. Between two real
    /// cards, the jokers must be able to stand for a built sequence joining them; jokers at
    /// the bottom of the run for one leading up to the cards above.
    fn movable_run_wild(&self, r: &PileRules, cards: &[Card], filter: RunFilter) -> usize {
        let len = cards.len();
        if r.wild_permissive {
            let mut n = 1;
            while n < len {
                let under = cards[len - n - 1];
                let over = cards[len - n];
                if !under.is_face_up() {
                    break;
                }
                if !under.is_joker()
                    && !over.is_joker()
                    && self.step_set_filtered(r, 1 << under.face(), filter) >> over.face() & 1 == 0
                {
                    break;
                }
                n += 1;
            }
            return n;
        }
        let top = cards[len - 1];
        let steps = |mut set: u64, k: usize| {
            for _ in 0..k {
                set = self.step_set_filtered(r, set, filter);
            }
            set
        };
        let any = r.admits & REAL_FACES;
        // The lowest real card of the run so far, and the jokers beneath it in the run.
        let (mut b, mut j) = if top.is_joker() {
            if !r.wild {
                return 1;
            }
            (None, 1usize)
        } else {
            (Some(top.face()), 0usize)
        };
        let mut n = 1;
        while n < len {
            let under = cards[len - n - 1];
            if !under.is_face_up() {
                break;
            }
            let ok = if under.is_joker() {
                r.wild
                    && match b {
                        Some(bf) => steps(any, j + 1) >> bf & 1 != 0,
                        None => steps(any, j) != 0,
                    }
            } else {
                let a = 1u64 << under.face();
                match b {
                    Some(bf) => steps(a, j + 1) >> bf & 1 != 0,
                    None => steps(a, j) != 0,
                }
            };
            if !ok {
                break;
            }
            if under.is_joker() {
                j += 1;
            } else {
                b = Some(under.face());
                j = 0;
            }
            n += 1;
        }
        n
    }

    /// Is pile `p` a whole run built under its own rule that starts at rank `from`?
    pub(crate) fn is_built_from(&self, p: u16, cards: &[Card], from: u8) -> bool {
        let fits = &self.rule(p).fits;
        cards
            .first()
            .is_some_and(|c| c.is_face_up() && c.rank() == from)
            && cards
                .windows(2)
                .all(|w| w[1].is_face_up() && fits[w[0].face() as usize] >> w[1].face() & 1 != 0)
    }

    /// Does the run on top of pile `p` (face up, each card fitting on the one below) include a
    /// card of rank `rank`?
    pub(crate) fn top_run_has_rank(&self, p: u16, cards: &[Card], rank: u8) -> bool {
        let fits = &self.rule(p).fits;
        let mut i = cards.len();
        while i > 0 {
            let c = cards[i - 1];
            if !c.is_face_up()
                || (i < cards.len() && fits[c.face() as usize] >> cards[i].face() & 1 == 0)
            {
                return false;
            }
            if c.rank() == rank {
                return true;
            }
            i -= 1;
        }
        false
    }

    /// True if all piles of group `gi` are interchangeable in state `s` (either always, or
    /// because the stock / tableau redeals that broke symmetry can no longer fire).
    #[inline]
    pub(crate) fn is_group_symmetric(&self, gi: usize, s: &State) -> bool {
        let g = &self.groups[gi];
        if g.symmetric {
            return true;
        }
        if g.symmetric_when_no_stock {
            if let Some(st) = &self.stock {
                if s.piles[st.pile as usize].is_empty()
                    && st.redeals != u32::MAX
                    && s.redeals_used >= st.redeals
                {
                    return true;
                }
            }
        }
        if g.symmetric_when_no_redeal {
            if let Some(rd) = &self.redeal {
                if rd.times != u32::MAX && s.redeals_used >= rd.times {
                    return true;
                }
            }
        }
        false
    }

    /// First empty pile of each symmetric group (first 64) and each symmetric sub-class (next 64):
    /// moving to another empty pile of the same group/class is equivalent.
    pub(crate) fn compute_first_empty(&self, s: &State) -> ([u16; 64], [u16; 64]) {
        let mut first_empty = [u16::MAX; 64];
        let mut class_empty = [u16::MAX; 64];
        for (gi, g) in self.groups.iter().enumerate() {
            if self.is_group_symmetric(gi, s) {
                if let Some(p) = g.piles().find(|&p| s.piles[p as usize].is_empty()) {
                    first_empty[gi] = p;
                }
            } else if !g.sym_classes.is_empty() {
                for cls in &g.sym_classes {
                    if cls.len() > 1 {
                        let cid = self.pile_sym_class[cls[0] as usize];
                        if cid != u16::MAX {
                            if let Some(&p) = cls.iter().find(|&&p| s.piles[p as usize].is_empty())
                            {
                                class_empty[cid as usize] = p;
                            }
                        }
                    }
                }
            }
        }
        (first_empty, class_empty)
    }

    /// Every legal move in this position, as single steps (stock deals are separate moves).
    pub fn legal_moves(&self, s: &State) -> Vec<Move> {
        if s.piles.len() != self.num_piles() {
            return Vec::new();
        }
        let mut out = Vec::new();
        self.gen_actions(s, None, &mut out);
        if self.can_deal(s) {
            out.push(Move::new(Action::Deal));
        }
        out
    }

    /// Is `mv` legal in `s`? (Including any talon steps it starts with.)
    pub fn is_legal(&self, s: &State, mv: Move) -> bool {
        if s.piles.len() != self.num_piles() {
            return false;
        }
        let mut st = s.clone();
        let mut j = Vec::new();
        for _ in 0..mv.talon {
            if !self.talon_step(&mut st, &mut j) {
                return false;
            }
        }
        let mut moves = Vec::new();
        match mv.action {
            Action::Deal => return self.can_deal(&st),
            _ => self.gen_actions_unpruned(&st, &mut moves),
        }
        moves.contains(&Move::new(mv.action))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::{Card, Suit};
    use crate::rules::{
        BuildBy, Cmp, Cond, DealStep, Dir, EmptyRule, GroupRules, MoveUnit, Pack, PileKind,
        RemovalKind, RemovalRules, Rules, SwapBases, Target,
    };

    fn card(s: &str) -> Card {
        s.parse().unwrap()
    }

    #[test]
    fn empty_full_and_swap_edge_cases() {
        let mut f = GroupRules::new("foundation", PileKind::Foundation, 2)
            .build(BuildBy::Suit, Dir::Up)
            .empty(EmptyRule::Rank(1))
            .max_cards(2);
        f.unique_suits = true;
        let mut r = Rules::new(
            "swap_and_full",
            Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2]),
            vec![
                GroupRules::new("cell", PileKind::Cell, 2)
                    .empty(EmptyRule::Any)
                    .moves(MoveUnit::Top)
                    .max_cards(1)
                    .swap_bases(SwapBases::BothSingle),
                f,
            ],
            vec![
                DealStep::to("cell").each(1),
                DealStep::to("foundation").rest(),
            ],
        );
        r.win = crate::rules::WinRule::AllFull {
            group: "foundation".into(),
        };
        let g = Game::new(r).unwrap();
        let mut s = g.deal(1);
        let c0 = g.groups[0].start;
        let f0 = g.groups[1].start;
        s.piles[c0 as usize] = vec![card("AS")];
        s.piles[(c0 + 1) as usize] = vec![card("2S")];
        s.piles[f0 as usize] = vec![card("AS")];
        s.piles[(f0 + 1) as usize].clear();

        // Swap between cell 0 and cell 1 is legal; emitted once (from < to) in legal_moves.
        assert!(g.can_swap(&s, c0, c0 + 1));
        assert!(g.is_legal(
            &s,
            Move::new(Action::Transfer {
                from: c0,
                to: c0 + 1,
                count: 1
            })
        ));
        assert!(g.is_legal(
            &s,
            Move::new(Action::Transfer {
                from: c0 + 1,
                to: c0,
                count: 1
            })
        ));
        let moves = g.legal_moves(&s);
        let swap_count = moves
            .iter()
            .filter(|m| {
                matches!(
                    m.action,
                    Action::Transfer { from, to, count: 1 }
                    if (from == c0 && to == c0 + 1) || (from == c0 + 1 && to == c0)
                )
            })
            .count();
        assert_eq!(swap_count, 1);

        // UniqueSuits blocks placing AS onto empty foundation f0+1 while f0 holds Spades,
        // and full f0 (max_cards=2) blocks any further placement.
        s.piles[f0 as usize].push(card("2S"));
        s.piles[c0 as usize] = vec![card("AS")];
        assert!(!g.is_legal(
            &s,
            Move::new(Action::Transfer {
                from: c0,
                to: f0,
                count: 1
            })
        ));
        assert!(!g.is_legal(
            &s,
            Move::new(Action::Transfer {
                from: c0,
                to: f0 + 1,
                count: 1
            })
        ));
    }

    #[test]
    fn compound_cond_leave_accept_and_empty_accept() {
        let mut t = GroupRules::new("tableau", PileKind::Tableau, 3)
            .build(BuildBy::Any, Dir::Any)
            .empty(EmptyRule::Any)
            .moves(MoveUnit::Top);
        t.can_leave_if = Some(Cond::All(vec![
            Cond::NonEmpty(Target::Pile {
                group: "cell".into(),
                pile: 0,
            }),
            Cond::Not(Box::new(Cond::Empty(Target::SelfPile))),
        ]));
        t.can_accept_if = Some(Cond::Any(vec![
            Cond::NonEmpty(Target::PrevPile),
            Cond::PileIndex { cmp: Cmp::Eq, n: 0 },
        ]));
        t.can_empty_accept_if = Some(Cond::Empty(Target::Pile {
            group: "cell".into(),
            pile: 0,
        }));
        let mut r = Rules::new(
            "compound_cond_test",
            Pack::new(&[Suit::Spades], &[1, 2, 3]),
            vec![
                GroupRules::new("cell", PileKind::Cell, 1)
                    .empty(EmptyRule::Any)
                    .moves(MoveUnit::Top)
                    .max_cards(1),
                t,
            ],
            vec![DealStep::to("tableau").each(1)],
        );
        r.win = crate::rules::WinRule::Empty(vec!["tableau".into()]);
        let g = Game::new(r).unwrap();
        let cell = g.groups[0].start;
        let t0 = g.groups[1].start;
        let mut s = g.deal(1);
        s.piles[cell as usize].clear();
        s.piles[t0 as usize] = vec![card("AS")];
        s.piles[(t0 + 1) as usize] = vec![card("2S")];
        s.piles[(t0 + 2) as usize].clear();

        // Cell is empty: can_leave_if fails, so tableau piles cannot leave.
        assert_eq!(g.movable(&s, t0), 0);
        // Put 3S in cell: tableau can leave, but now empty t0+2 fails can_empty_accept_if (cell empty).
        s.piles[cell as usize] = vec![card("3S")];
        assert_eq!(g.movable(&s, t0), 1);
        assert!(!g.is_legal(
            &s,
            Move::new(Action::Transfer {
                from: t0,
                to: t0 + 2,
                count: 1
            })
        ));
        // t0+1 has PrevPile (t0) non-empty, so t0+1 accepts from cell or t0.
        assert!(g.is_legal(
            &s,
            Move::new(Action::Transfer {
                from: cell,
                to: t0 + 1,
                count: 1
            })
        ));
    }

    #[test]
    fn extract_removal_and_invalid_move_safety() {
        let mut r = Rules::new(
            "extract_remove",
            Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3, 12]),
            vec![
                GroupRules::new("tableau", PileKind::Tableau, 2)
                    .build(BuildBy::Any, Dir::Any)
                    .empty(EmptyRule::Any)
                    .moves(MoveUnit::Top),
                GroupRules::new("discard", PileKind::Foundation, 1)
                    .build(BuildBy::Any, Dir::Any)
                    .empty(EmptyRule::Any),
            ],
            vec![
                DealStep::to("tableau").each(2),
                DealStep::to("discard").rest(),
            ],
        );
        r.extract_second = Some(crate::rules::ExtractSecond::new("tableau", &["discard"]));
        r.removal = vec![RemovalRules::new(
            RemovalKind::PairsSum {
                total: 13,
                alone: vec![],
            },
            &["tableau"],
            "discard",
        )];
        let g = Game::new(r).unwrap();
        let t0 = g.groups[0].start;
        let d0 = g.groups[1].start;
        let mut s = g.deal(1);
        s.piles[t0 as usize] = vec![card("2S"), card("AS")];
        s.piles[(t0 + 1) as usize] = vec![card("QH")];

        let moves = g.legal_moves(&s);
        assert!(moves
            .iter()
            .any(|m| m.action == Action::Extract { from: t0, to: d0 }));
        assert!(moves.iter().any(|m| matches!(
            m.action,
            Action::Remove { n: 2, piles, .. } if piles[..2] == [t0, t0 + 1]
        )));

        // Public API never panics on out-of-range pile indices or malformed state.
        assert!(!g.is_legal(
            &s,
            Move::new(Action::Transfer {
                from: 99,
                to: 100,
                count: 1
            })
        ));
        assert!(!g.is_legal(&s, Move::new(Action::Extract { from: 99, to: 100 })));
        let bad_state = State {
            piles: vec![],
            redeals_used: 0,
            base_rank: None,
            seed: 0,
            aux: [0, 0],
        };
        assert!(g.legal_moves(&bad_state).is_empty());
        assert!(!g.is_legal(&bad_state, Move::new(Action::Deal)));
    }
}
