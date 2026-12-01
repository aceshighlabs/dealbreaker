//! Reversible state transitions, talon/redeal execution, settling, and win checks.

mod ops;
mod settle;
mod stock;

use crate::card::Card;
use crate::rules::{EmptyRule, PileKind};

use super::counters::AuxCtx;
use super::{Action, Game, IllegalMove, Move, Op, State, Win};

impl Game {
    /// A joker has left `pile`: its remaining cards go face down back to the stock, which is
    /// then shuffled. The shuffle depends on the seed and on the stock's contents only, so
    /// states that differ just by which pile was emptied shuffle alike.
    fn detonate(&self, s: &mut State, j: &mut Vec<Op>, pile: u16) {
        let Some(sp) = self.stock_pile else { return };
        let n = s.piles[pile as usize].len() as u16;
        if n > 0 {
            self.push(
                s,
                j,
                Op::Turn {
                    from: pile,
                    to: sp,
                    count: n,
                    up: false,
                },
            );
        }
        let salt = s.piles[sp as usize]
            .iter()
            .fold(0x2545_f491_4f6c_dd1d_u64, |h, c| {
                (h ^ c.face() as u64)
                    .wrapping_mul(0x9e37_79b9_7f4a_7c15)
                    .rotate_left(23)
            });
        self.shuffle_pile_salted(s, j, sp, salt);
    }

    /// Play a move, recording how to undo it in `j`. The move must be legal.
    pub(crate) fn apply(&self, s: &mut State, mv: Move, j: &mut Vec<Op>) {
        for _ in 0..mv.talon {
            let ok = self.talon_step(s, j);
            debug_assert!(ok, "talon step not possible");
        }
        match mv.action {
            Action::Transfer { from, to, count } => {
                self.aux_update(
                    s,
                    j,
                    AuxCtx::Transfer {
                        from,
                        to,
                        n: count as usize,
                    },
                );
                if self.can_swap(s, from, to) {
                    self.push(s, j, Op::SwapPiles(from, to));
                    self.settle_with(s, j, &[]);
                    if self.group_of(from).swap_on_waste_match.is_some() && !self.talon_step(s, j) {
                        // The stock can do nothing: the waste's top card is turned face down, so
                        // it matches nothing and no card moves again.
                        if let Some(w) = self.waste {
                            self.push(s, j, Op::Flip(w));
                        }
                    }
                } else {
                    if let Some(discard) = self.group_of(to).replace_on_drop {
                        let existing = s.piles[to as usize].len() as u16;
                        if existing > 0 {
                            self.push(
                                s,
                                j,
                                Op::Shift {
                                    from: to,
                                    to: discard,
                                    count: existing,
                                },
                            );
                        }
                    }
                    if !self.group_of(to).push_off_to.is_empty() && !s.piles[to as usize].is_empty()
                    {
                        let Some(push_dest) = self.find_push_off_target(s, to) else {
                            debug_assert!(false, "legal push_off_to target");
                            return;
                        };
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: to,
                                to: push_dest,
                                count: 1,
                            },
                        );
                    }
                    if self.group_of(from).move_face_down_top
                        && s.piles[from as usize]
                            .last()
                            .is_some_and(|c| !c.is_face_up())
                    {
                        self.push(s, j, Op::Flip(from));
                    }
                    let bomb = self.group_of(from).joker_bomb
                        && s.piles[from as usize].last().is_some_and(|c| c.is_joker());
                    self.push(s, j, Op::Shift { from, to, count });
                    if self.group_of(from).refill_self_on_leave {
                        if let Some(sp) = self.stock_pile {
                            if !s.piles[sp as usize].is_empty() {
                                self.deal_from_stock(s, j, sp, from, 1);
                            }
                        }
                    }
                    if let Some(lr) = self.group_of(from).refill_group_on_leave {
                        if s.piles[from as usize].is_empty() {
                            self.refill_on_leave(s, j, lr);
                        }
                    }
                    if bomb {
                        self.detonate(s, j, from);
                    }
                    if let Some(lg) = self.latch_group {
                        if self.stock_pile == Some(from) {
                            let now = s.piles[from as usize].is_empty()
                                || self.groups[lg as usize]
                                    .piles()
                                    .all(|q| !s.piles[q as usize].is_empty());
                            let was = s.base_rank.is_some();
                            if now != was {
                                self.push(s, j, Op::SetLatch { was, now });
                            }
                        }
                    }
                    if let Some(cb) = &self.choose_base {
                        if s.base_rank.is_none() && self.group_of(to).kind == PileKind::Foundation {
                            if let Some(top) = s.piles[to as usize].last() {
                                self.push(s, j, Op::SetBaseRank(top.rank()));
                            } else {
                                debug_assert!(false, "choose_base target pile must be non-empty");
                            }
                            if cb.refill_from_stock {
                                if let Some(sp) = self.stock_pile {
                                    for p in self.groups[cb.from_group as usize].piles() {
                                        if s.piles[p as usize].is_empty()
                                            && !s.piles[sp as usize].is_empty()
                                        {
                                            self.deal_from_stock(s, j, sp, p, 1);
                                        }
                                    }
                                }
                            }
                            if cb.deal_waste {
                                if let Some(st) = &self.stock {
                                    if st.target_kind == PileKind::Waste
                                        && !s.piles[st.pile as usize].is_empty()
                                    {
                                        let dest = self.groups[st.target as usize].start;
                                        self.deal_from_stock(s, j, st.pile, dest, 1);
                                    }
                                }
                            }
                        }
                    }
                    self.settle_with(s, j, &[from]);
                    if let Some(r) = &self.rounds {
                        self.round_after_move(s, j, r);
                    }
                    if let Some(st) = &self.stock {
                        if st.deal_after_play_to == Some(self.pile_group[to as usize])
                            && self.pile_group[from as usize] == st.target
                        {
                            self.talon_step(s, j);
                        }
                    }
                }
            }
            Action::Pick { from, to, index } => {
                self.push(s, j, Op::Pick { from, to, index });
                self.settle_with(s, j, &[from]);
            }
            Action::Deal => {
                let ok = self.talon_step(s, j);
                debug_assert!(ok);
            }
            Action::Remove { rule, n, piles } => {
                let to = self.removal[rule as usize].to;
                for &from in &piles[..n as usize] {
                    self.push(s, j, Op::Shift { from, to, count: 1 });
                }
                self.settle_with(s, j, &piles[..n as usize]);
            }
            Action::RemoveRange { rule, start, len } => {
                let to = self.removal[rule as usize].to;
                for from in start..start + len {
                    self.push(s, j, Op::Shift { from, to, count: 1 });
                }
                let touched: Vec<u16> = (start..start + len).collect();
                self.settle_with(s, j, &touched);
            }
            Action::Extract { from, to } => {
                self.aux_update(s, j, AuxCtx::Extract);
                let n = s.piles[from as usize].len() as u16;
                if n < 2 {
                    debug_assert!(false, "extract requires at least 2 cards");
                    return;
                }
                self.push(
                    s,
                    j,
                    Op::Swap {
                        pile: from,
                        i: n - 2,
                        j: n - 1,
                    },
                );
                self.push(s, j, Op::Shift { from, to, count: 1 });
                self.settle_with(s, j, &[from]);
            }
            Action::DealSecondary { from, to } => {
                self.deal_from_stock(s, j, from, to, 1);
                self.settle_with(s, j, &[from]);
            }
        }
    }

    /// Play a move on a state, appending undo operations to `j`. Returns an error if illegal.
    pub(crate) fn play_with_journal(
        &self,
        s: &mut State,
        mv: Move,
        j: &mut Vec<Op>,
    ) -> Result<(), IllegalMove> {
        if !self.is_legal(s, mv) {
            return Err(IllegalMove(mv));
        }
        self.apply(s, mv, j);
        Ok(())
    }

    /// Undo moves recorded in `j` back to `mark`.
    #[allow(dead_code)]
    pub(crate) fn undo(&self, s: &mut State, j: &mut Vec<Op>, mark: usize) {
        self.undo_to(s, j, mark);
    }

    /// Play a move on a state. Returns an error if it isn't legal.
    pub fn play(&self, s: &mut State, mv: Move) -> Result<(), IllegalMove> {
        let mut j = Vec::new();
        self.play_with_journal(s, mv, &mut j)
    }

    /// Has the game been won?
    pub fn is_won(&self, s: &State) -> bool {
        if s.piles.len() != self.num_piles() {
            return false;
        }
        if let Some(b) = self.hooks.as_ref().and_then(|h| h.is_won(self, s)) {
            return b;
        }
        match &self.win {
            Win::AllOnFoundations => self.cards_home(s) == self.cards_to_home(),
            Win::Empty(gs) => gs.iter().all(|&g| {
                self.groups[g as usize]
                    .piles()
                    .all(|p| s.piles[p as usize].is_empty())
            }),
            Win::PilesEmpty(gi, piles, gs) => {
                let start = self.groups[*gi as usize].start;
                piles
                    .iter()
                    .all(|&i| s.piles[(start + i) as usize].is_empty())
                    && gs.iter().all(|&g| {
                        self.groups[g as usize]
                            .piles()
                            .all(|p| s.piles[p as usize].is_empty())
                    })
            }
            Win::RingRuns(gi, runs, len) => {
                let g = &self.groups[*gi as usize];
                let (n, len, runs) = (g.count as i32, *len as usize, *runs as usize);
                if runs == 0 || len == 0 {
                    return false;
                }
                let rows: Vec<(i32, Card)> = g
                    .piles()
                    .enumerate()
                    .filter_map(|(i, p)| s.piles[p as usize].last().map(|&c| (i as i32, c)))
                    .collect();
                if rows.len() != runs * len {
                    return false;
                }
                let Some(first) = rows.iter().position(|(_, c)| c.rank() == 1) else {
                    return false;
                };
                (0..runs).all(|k| {
                    let at = |x: usize| rows[(first + k * len + x) % rows.len()];
                    let (a, z) = (at(0), at(len - 1));
                    (z.0 - a.0).rem_euclid(n) == len as i32 - 1
                        && (0..len).all(|x| {
                            let (_, c) = at(x);
                            c.suit() == a.1.suit() && c.rank() as usize == x + 1
                        })
                })
            }
            Win::AtMostPiles(gi, n) => {
                self.groups[*gi as usize]
                    .piles()
                    .filter(|&p| !s.piles[p as usize].is_empty())
                    .count()
                    <= *n as usize
                    && self
                        .stock
                        .as_ref()
                        .is_none_or(|st| s.piles[st.pile as usize].is_empty())
            }
            Win::Rows(gi, len, _first) => {
                let g = &self.groups[*gi as usize];
                let Some(cols) = g.columns.filter(|&c| c > 0) else {
                    debug_assert!(false, "Win::Rows requires grid layout");
                    return false;
                };
                (0..g.count / cols).all(|row| self.row_prefix(s, *gi, row) >= *len as usize)
            }
            Win::Score(n) => self.score(s).is_some_and(|v| v >= *n),
            Win::RoundScore(n) => {
                self.rounds
                    .as_ref()
                    .is_some_and(|r| !s.piles[r.starter as usize].is_empty())
                    && i32::from(s.aux[0]) >= *n as i32
            }
            Win::EachRowScore(n) => self
                .score
                .as_ref()
                .is_some_and(|sc| sc.every_row_scores(s, *n)),
            Win::PackOrder(gi) => {
                let n = self.nranks as usize;
                let (suits, ranks) = (&self.rules.pack.suits, &self.rules.pack.ranks);
                self.groups[*gi as usize].piles().enumerate().all(|(i, p)| {
                    matches!(s.piles[p as usize].as_slice(),
                        [c] if !c.is_joker()
                            && suits.get(i / n) == Some(&c.suit())
                            && ranks.get(i % n) == Some(&c.rank()))
                })
            }
            Win::ColorSplit(gi, red) => {
                let g = &self.groups[*gi as usize];
                g.piles().enumerate().all(|(i, p)| {
                    let want = if (i as u16) < *red {
                        crate::card::Color::Red
                    } else {
                        crate::card::Color::Black
                    };
                    s.piles[p as usize]
                        .iter()
                        .all(|c| c.is_joker() || c.color() == want)
                })
            }
            Win::AllFull(gi) => self.groups[*gi as usize].piles().all(|p| {
                let pile = &s.piles[p as usize];
                pile.len() == self.rule(p).max_cards as usize
                    && pile.first().is_some_and(|&c| self.empty_accepts(p, c, s))
            }),
            Win::Count(g, n) => {
                self.groups[*g as usize]
                    .piles()
                    .map(|p| s.piles[p as usize].len())
                    .sum::<usize>()
                    >= *n as usize
            }
            Win::TargetCard {
                group,
                discard,
                cards,
                ..
            } => {
                let target = s.aux[0];
                if !(0..52).contains(&target) {
                    return false;
                }
                let have: usize = self.groups[*discard as usize]
                    .piles()
                    .map(|p| s.piles[p as usize].len())
                    .sum();
                let p0 = self.groups[*group as usize].start as usize;
                have >= *cards as usize
                    && s.piles[p0]
                        .first()
                        .is_some_and(|c| !c.is_joker() && i16::from(c.face()) == target)
            }
            Win::CountAndEmpty(g, n, empty) => {
                self.groups[*g as usize]
                    .piles()
                    .map(|p| s.piles[p as usize].len())
                    .sum::<usize>()
                    >= *n as usize
                    && empty.iter().all(|&e| {
                        self.groups[e as usize]
                            .piles()
                            .all(|p| s.piles[p as usize].is_empty())
                    })
            }
            Win::CountAndSpread(g, n, spread) => {
                let f_cards: usize = self.groups[*g as usize]
                    .piles()
                    .map(|p| s.piles[p as usize].len())
                    .sum();
                let s_cards: usize = self.groups[*spread as usize]
                    .piles()
                    .map(|p| s.piles[p as usize].len())
                    .sum();
                let total: usize = s.piles.iter().map(|p| p.len()).sum();
                f_cards >= *n as usize
                    && f_cards + s_cards == total
                    && self.groups[*spread as usize]
                        .piles()
                        .all(|p| s.piles[p as usize].len() <= 1)
            }
            Win::PilesBuilt {
                group,
                length,
                has_build,
                empty,
                non_empty,
                pile,
                bottom,
            } => {
                if !empty.iter().all(|&g| {
                    self.groups[g as usize]
                        .piles()
                        .all(|p| s.piles[p as usize].is_empty())
                }) {
                    return false;
                }
                let check_pile = |cards: &[Card]| -> bool {
                    if let Some(l) = length {
                        if cards.len() != *l as usize {
                            return false;
                        }
                    }
                    if let Some(b) = bottom {
                        if cards.first().is_some_and(|c| c.rank() != *b) {
                            return false;
                        }
                    }
                    if *has_build {
                        let Some(fits) = self.row_win_fits.as_ref() else {
                            debug_assert!(false, "has_build requires row_win_fits");
                            return false;
                        };
                        if cards.iter().any(|c| !c.is_face_up()) {
                            return false;
                        }
                        if !cards
                            .windows(2)
                            .all(|w| fits[w[0].face() as usize] >> w[1].face() & 1 != 0)
                        {
                            return false;
                        }
                    }
                    true
                };
                if let Some(pi) = pile {
                    let p = (self.groups[*group as usize].start + *pi) as usize;
                    let cards = &s.piles[p];
                    if (*non_empty || length.is_some()) && cards.is_empty() {
                        return false;
                    }
                    return check_pile(cards);
                }
                let mut any = false;
                for p in self.groups[*group as usize].piles() {
                    let cards = &s.piles[p as usize];
                    if cards.is_empty() {
                        continue;
                    }
                    any = true;
                    if !check_pile(cards) {
                        return false;
                    }
                }
                !*non_empty || any
            }
            Win::AllIsolated { group, empty } => {
                if !empty.iter().all(|&g| {
                    self.groups[g as usize]
                        .piles()
                        .all(|p| s.piles[p as usize].is_empty())
                }) {
                    return false;
                }
                let g = &self.groups[*group as usize];
                let Some(cols) = g.columns.filter(|&c| c > 0) else {
                    debug_assert!(false, "Win::AllIsolated requires grid layout");
                    return false;
                };
                for p in g.piles() {
                    if s.piles[p as usize].is_empty() {
                        continue;
                    }
                    let i = p - g.start;
                    if (i >= cols && !s.piles[(p - cols) as usize].is_empty())
                        || (i + cols < g.count && !s.piles[(p + cols) as usize].is_empty())
                    {
                        return false;
                    }
                }
                true
            }
        }
    }

    /// Cards on foundations, jokers left out.
    pub(crate) fn cards_home(&self, s: &State) -> usize {
        let piles = self
            .groups
            .iter()
            .filter(|g| g.kind == PileKind::Foundation)
            .flat_map(|g| g.piles());
        if self.jokers == 0 {
            piles.map(|p| s.piles[p as usize].len()).sum()
        } else {
            piles
                .flat_map(|p| &s.piles[p as usize])
                .filter(|c| !c.is_joker())
                .count()
        }
    }

    /// Cards that must reach the foundations to win "all on foundations": every card but the
    /// jokers, which are helpers and may end anywhere.
    pub(crate) fn cards_to_home(&self) -> usize {
        self.total_cards as usize - self.jokers as usize
    }

    /// How many piles from the start of a grid row hold a built sequence (one card each,
    /// starting with the first-column rank).
    pub(crate) fn row_prefix(&self, s: &State, gi: u16, row: u16) -> usize {
        let g = &self.groups[gi as usize];
        let cols = g.columns.unwrap_or(g.count);
        let base = g.start + row * cols;
        let mut n = 0;
        // What the previous card could be (a joker: anything that keeps the row built).
        let mut prev: Option<u64> = None;
        for p in base..base + cols {
            let pile = &s.piles[p as usize];
            let [c] = pile.as_slice() else { break };
            if !c.is_face_up() {
                break;
            }
            let r = self.rule(p);
            let allowed = match prev {
                None => match r.empty {
                    EmptyRule::AfterLeft { first } | EmptyRule::AfterNeighbor { first } => {
                        self.rank_faces[first as usize]
                    }
                    _ => g.row_start.map_or(0, |k| self.rank_faces[k as usize]),
                },
                Some(set) => match &self.row_win_fits {
                    Some(fits) => {
                        let mut out = 0u64;
                        let mut m = set;
                        while m != 0 {
                            let f = m.trailing_zeros() as usize;
                            m &= m - 1;
                            out |= fits[f];
                        }
                        out
                    }
                    None => self.step_set(r, set, false),
                },
            };
            let id = if c.is_joker() {
                if !r.wild || allowed == 0 {
                    break;
                }
                allowed
            } else {
                if allowed >> c.face() & 1 == 0 {
                    break;
                }
                1 << c.face()
            };
            prev = Some(id);
            n += 1;
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::{Card, Suit};
    use crate::presets;
    use crate::rules::{
        AuxEvent, AuxOp, AuxRules, AuxUpdate, BuildBy, DealStep, Dir, EmptyRule, GroupRules,
        MoveUnit, Pack, PileKind, RedealHow, RedealRules, RemovalKind, RemovalRules, Rules,
    };

    fn card(s: &str) -> Card {
        s.parse().unwrap()
    }

    fn assert_round_trip(g: &Game, s: &mut State, mv: Move) {
        let orig = s.clone();
        let mut j = Vec::new();
        g.play_with_journal(s, mv, &mut j).unwrap();
        g.undo(s, &mut j, 0);
        assert_eq!(*s, orig);
        assert!(j.is_empty());
    }

    #[test]
    fn undo_round_trips_deals_redeals_and_flips() {
        // Klondike deals, waste redeals, and exposed-card auto-flips.
        let mut kr = presets::klondike1();
        kr.stock.as_mut().unwrap().unlimited_redeals = false;
        kr.stock.as_mut().unwrap().redeals = 2;
        let kg = Game::new(kr).unwrap();
        let mut ks = kg.deal(1);
        let mut j = Vec::new();
        let start = ks.clone();
        while kg.can_deal(&ks) && ks.redeals_used == 0 {
            let mark = j.len();
            let before = ks.clone();
            kg.play_with_journal(&mut ks, Move::new(Action::Deal), &mut j)
                .unwrap();
            let after = ks.clone();
            kg.undo(&mut ks, &mut j, mark);
            assert_eq!(ks, before);
            kg.play_with_journal(&mut ks, Move::new(Action::Deal), &mut j)
                .unwrap();
            assert_eq!(ks, after);
        }
        // Trigger a redeal too, then undo all the way back to initial deal.
        if kg.can_deal(&ks) {
            kg.play_with_journal(&mut ks, Move::new(Action::Deal), &mut j)
                .unwrap();
            assert_eq!(ks.redeals_used, 1);
        }
        kg.undo(&mut ks, &mut j, 0);
        assert_eq!(ks, start);

        // Tableau auto-flip on move: move face-up top card off a face-down card.
        let mut r_flip = Rules::new(
            "flip_roundtrip",
            Pack::new(&[Suit::Spades], &[1, 2]),
            vec![GroupRules::new("tableau", PileKind::Tableau, 2)
                .build(BuildBy::Any, Dir::Any)
                .empty(EmptyRule::Any)
                .moves(MoveUnit::Top)],
            vec![
                DealStep::to("tableau").piles(&[0]).each(1).down(),
                DealStep::to("tableau").piles(&[0]).each(1),
            ],
        );
        r_flip.win = crate::rules::WinRule::Empty(vec!["tableau".into()]);
        let fg = Game::new(r_flip).unwrap();
        let mut fs = fg.deal(1);
        let t0 = fg.groups[0].start;
        fs.piles[t0 as usize] = vec![card("AS").down(), card("2S")];
        fs.piles[(t0 + 1) as usize].clear();
        assert_round_trip(
            &fg,
            &mut fs,
            Move::new(Action::Transfer {
                from: t0,
                to: t0 + 1,
                count: 1,
            }),
        );
    }

    #[test]
    fn undo_round_trips_shuffles_refills_compacts_aux_and_removals() {
        // 1) Shuffle redeal round-trip (La Belle Lucie).
        let lbl = Game::new(presets::la_belle_lucie()).unwrap();
        let mut s_lbl = lbl.deal(1);
        assert_round_trip(&lbl, &mut s_lbl, Move::new(Action::Deal));

        // 2) Refill + compact + aux counter update round-trip.
        let mut t = GroupRules::new("tableau", PileKind::Tableau, 3)
            .build(BuildBy::Any, Dir::Any)
            .empty(EmptyRule::Any)
            .moves(MoveUnit::Top);
        t.compact = true;
        t.refill_from = vec!["reserve".into()];
        let mut r = Rules::new(
            "compact_refill_aux",
            Pack::new(&[Suit::Spades], &[1, 2, 3, 4]),
            vec![
                GroupRules::new("reserve", PileKind::Reserve, 1).moves(MoveUnit::Top),
                t,
                GroupRules::new("foundation", PileKind::Foundation, 1)
                    .build(BuildBy::Any, Dir::Any)
                    .empty(EmptyRule::Any),
            ],
            vec![
                DealStep::to("tableau").each(1),
                DealStep::to("reserve").rest(),
            ],
        );
        r.aux = Some(AuxRules {
            initial: [0, 0],
            updates: vec![AuxUpdate {
                on: AuxEvent::Transfer {
                    from: None,
                    to: Some("foundation".into()),
                },
                when: None,
                slot: 0,
                op: AuxOp::Add {
                    by: 1,
                    modulo: None,
                    floor: None,
                },
            }],
            gates: vec![],
        });
        let g = Game::new(r).unwrap();
        let res = g.groups[0].start;
        let t0 = g.groups[1].start;
        let f0 = g.groups[2].start;
        let mut s = g.deal(1);
        assert_eq!(s.piles[res as usize].len(), 1);
        // Move t0 to f0: compacts tableau, refills from reserve, increments aux[0].
        assert_round_trip(
            &g,
            &mut s,
            Move::new(Action::Transfer {
                from: t0,
                to: f0,
                count: 1,
            }),
        );

        // 3) Removal round-trip (Pyramid).
        let pyr = Game::new(presets::pyramid()).unwrap();
        let mut s_pyr = pyr.deal(1);
        let rem = pyr
            .legal_moves(&s_pyr)
            .into_iter()
            .find(|m| matches!(m.action, Action::Remove { .. }))
            .expect("pyramid seed 1 has a removal");
        assert_round_trip(&pyr, &mut s_pyr, rem);

        // 4) ShuffleRedeal + Removal with custom rules.
        let mut r_shuf = Rules::new(
            "shuffle_redeal_unit",
            Pack::new(&[Suit::Spades], &[1, 2, 3, 4]),
            vec![
                GroupRules::new("tableau", PileKind::Tableau, 2)
                    .moves(MoveUnit::None)
                    .empty(EmptyRule::None),
                GroupRules::new("discard", PileKind::Foundation, 1),
            ],
            vec![DealStep::to("tableau").each(2)],
        );
        r_shuf.redeal = Some(RedealRules::new("tableau", RedealHow::ShuffleRedeal));
        r_shuf.removal = vec![RemovalRules::new(
            RemovalKind::PairsSum {
                total: 5,
                alone: vec![],
            },
            &["tableau"],
            "discard",
        )];
        let g_shuf = Game::new(r_shuf).unwrap();
        let mut s_shuf = g_shuf.deal(3);
        assert_round_trip(&g_shuf, &mut s_shuf, Move::new(Action::Deal));
    }

    #[test]
    fn play_returns_illegal_move_on_invalid_inputs() {
        let g = Game::new(presets::freecell()).unwrap();
        let mut s = g.deal(1);
        let orig = s.clone();
        let bad = Move::new(Action::Transfer {
            from: 99,
            to: 100,
            count: 1,
        });
        assert_eq!(g.play(&mut s, bad), Err(IllegalMove(bad)));
        assert_eq!(s, orig);
        assert!(!g.is_won(&State {
            piles: vec![],
            redeals_used: 0,
            base_rank: None,
            seed: 0,
            aux: [0, 0],
        }));
    }
}
