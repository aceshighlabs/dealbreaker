//! Multi-round cribbage/hand dealing and end-of-round progression.

use crate::card::Card;

use super::super::super::{Game, Op, Rounds, State};

impl Game {
    /// The stock deals a round: the last round (if scored) is swept to the discard pile, then
    /// the crib's face-down cards and the first hand are dealt.
    pub(super) fn round_deal(&self, s: &mut State, j: &mut Vec<Op>, r: &Rounds) {
        let Some(sp) = self.stock_pile else {
            debug_assert!(false, "rounds need a stock");
            return;
        };
        let sweep = |this: &Game, s: &mut State, j: &mut Vec<Op>, p: u16| {
            let n = s.piles[p as usize].len() as u16;
            if n > 0 {
                this.push(
                    s,
                    j,
                    Op::Shift {
                        from: p,
                        to: r.discard,
                        count: n,
                    },
                );
            }
        };
        if !s.piles[r.starter as usize].is_empty() {
            for &h in r.hands.iter().rev() {
                for p in self.groups[h as usize].piles().rev() {
                    sweep(self, s, j, p);
                }
            }
            for p in self.groups[r.crib as usize].piles().rev() {
                sweep(self, s, j, p);
            }
            sweep(self, s, j, r.starter);
        }
        let crib = self.groups[r.crib as usize].start;
        for k in 0..r.crib_down {
            if !s.piles[sp as usize].is_empty() {
                self.deal_down(s, j, sp, crib + k);
            }
        }
        let hand = self.groups[r.hands[0] as usize].start;
        for k in 0..r.hand_size {
            if !s.piles[sp as usize].is_empty() {
                self.deal_from_stock(s, j, sp, hand + k, 1);
            }
        }
    }

    /// Cards in the stock a round's deal needs.
    pub(crate) fn round_cards(&self, r: &Rounds) -> usize {
        r.crib_down as usize + r.hands.len() * r.hand_size as usize + 1
    }

    /// What follows a move in a round game: the second hand is dealt once its time comes, and a
    /// round whose crib and hands are full is scored.
    pub(in crate::game::play) fn round_after_move(
        &self,
        s: &mut State,
        j: &mut Vec<Op>,
        r: &Rounds,
    ) {
        let Some(sp) = self.stock_pile else {
            debug_assert!(false, "rounds need a stock");
            return;
        };
        let crib: Vec<u16> = self.groups[r.crib as usize].piles().collect();
        if r.hands.len() == 2 {
            let h2 = self.groups[r.hands[1] as usize].start;
            let n = r.next_hand_after as usize;
            if crib[..n].iter().all(|&p| !s.piles[p as usize].is_empty())
                && crib[n..].iter().all(|&p| s.piles[p as usize].is_empty())
                && s.piles[h2 as usize].is_empty()
            {
                for k in 0..r.hand_size {
                    if !s.piles[sp as usize].is_empty() {
                        self.deal_from_stock(s, j, sp, h2 + k, 1);
                    }
                }
            }
        }
        let full = crib.iter().all(|&p| !s.piles[p as usize].is_empty())
            && r.hands.iter().all(|&h| {
                let start = self.groups[h as usize].start;
                (0..r.keep).all(|k| !s.piles[(start + k) as usize].is_empty())
            });
        if !full || !s.piles[r.starter as usize].is_empty() || s.piles[sp as usize].is_empty() {
            return;
        }
        for &p in &crib {
            if s.piles[p as usize].last().is_some_and(|c| !c.is_face_up()) {
                self.push(s, j, Op::Flip(p));
            }
        }
        self.deal_from_stock(s, j, sp, r.starter, 1);
        let Some(&starter) = s.piles[r.starter as usize].last() else {
            debug_assert!(false, "starter card was just dealt");
            return;
        };
        let top = |p: u16| s.piles[p as usize].last().copied();
        let line = |piles: Vec<u16>| -> Vec<Card> { piles.into_iter().filter_map(top).collect() };
        let mut points =
            crate::score::cribbage_hand(&r.points, &line(crib.clone()), Some(starter), true);
        for &h in &r.hands {
            let start = self.groups[h as usize].start;
            points += crate::score::cribbage_hand(
                &r.points,
                &line((start..start + r.keep).collect()),
                Some(starter),
                true,
            );
        }
        if starter.rank() == 11 {
            points += r.points.heels;
        }
        let was = s.aux[0];
        let now = was.saturating_add(points.min(i16::MAX as u32) as i16);
        self.push(s, j, Op::SetAux { slot: 0, was, now });
    }
}
