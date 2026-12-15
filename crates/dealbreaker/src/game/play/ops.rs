//! Primitive reversible [`Op`] execution, journaling, undo, and seeded pile shuffling.

use crate::rng::Rng;

use super::super::{Game, Op, State};

impl Game {
    /// Execute a single primitive [`Op`] on `s`.
    #[inline]
    pub(crate) fn do_op(&self, s: &mut State, op: Op) {
        match op {
            Op::Shift { from, to, count } => {
                let (from, to) = (from as usize, to as usize);
                if from == to || count == 0 {
                    debug_assert!(from != to || count == 0, "shift with from == to");
                    return;
                }
                if count == 1 {
                    debug_assert!(!s.piles[from].is_empty(), "shift from empty pile");
                    if let Some(c) = s.piles[from].pop() {
                        s.piles[to].push(c);
                    }
                } else {
                    debug_assert!(
                        s.piles[from].len() >= count as usize,
                        "shift count exceeds pile length"
                    );
                    let at = s.piles[from].len().saturating_sub(count as usize);
                    if from < to {
                        let (left, right) = s.piles.split_at_mut(to);
                        let src = &mut left[from];
                        right[0].extend_from_slice(&src[at..]);
                        src.truncate(at);
                    } else {
                        let (left, right) = s.piles.split_at_mut(from);
                        let src = &mut right[0];
                        left[to].extend_from_slice(&src[at..]);
                        src.truncate(at);
                    }
                }
            }
            Op::Turn {
                from,
                to,
                count,
                up,
            } => {
                debug_assert!(
                    s.piles[from as usize].len() >= count as usize,
                    "turn from pile with fewer than count cards"
                );
                for _ in 0..count {
                    if let Some(c) = s.piles[from as usize].pop() {
                        s.piles[to as usize].push(if up { c.up() } else { c.down() });
                    }
                }
            }
            Op::Pick { from, to, index } => {
                debug_assert!(
                    (index as usize) < s.piles[from as usize].len(),
                    "pick index out of bounds"
                );
                if (index as usize) < s.piles[from as usize].len() {
                    let c = s.piles[from as usize].remove(index as usize);
                    s.piles[to as usize].push(c);
                }
            }
            Op::Flip(p) => {
                debug_assert!(!s.piles[p as usize].is_empty(), "flip empty pile");
                if let Some(c) = s.piles[p as usize].last_mut() {
                    *c = c.flipped();
                }
            }
            Op::Redeal => s.redeals_used += 1,
            Op::SetBaseRank(r) => s.base_rank = Some(r),
            Op::SetLatch { now, .. } => s.base_rank = now.then_some(1),
            Op::Swap { pile, i, j } => {
                debug_assert!(
                    (i as usize) < s.piles[pile as usize].len()
                        && (j as usize) < s.piles[pile as usize].len(),
                    "swap index out of bounds"
                );
                s.piles[pile as usize].swap(i as usize, j as usize);
            }
            Op::SwapPiles(a, b) => s.piles.swap(a as usize, b as usize),
            Op::Shuffled(_) => {}
            Op::SetAux { slot, now, .. } => s.aux[slot as usize] = now,
        }
    }

    /// Invert a single primitive [`Op`] on `s`.
    #[inline]
    fn undo_op(&self, s: &mut State, op: Op) {
        match op {
            Op::Shift { from, to, count } => self.do_op(
                s,
                Op::Shift {
                    from: to,
                    to: from,
                    count,
                },
            ),
            Op::Turn {
                from,
                to,
                count,
                up,
            } => self.do_op(
                s,
                Op::Turn {
                    from: to,
                    to: from,
                    count,
                    up: !up,
                },
            ),
            Op::Pick { from, to, index } => {
                debug_assert!(
                    !s.piles[to as usize].is_empty(),
                    "pick undo from empty pile"
                );
                if let Some(c) = s.piles[to as usize].pop() {
                    let idx = (index as usize).min(s.piles[from as usize].len());
                    s.piles[from as usize].insert(idx, c);
                }
            }
            Op::Flip(p) => self.do_op(s, Op::Flip(p)),
            Op::Redeal => {
                debug_assert!(s.redeals_used > 0, "redeal undo underflow");
                s.redeals_used = s.redeals_used.saturating_sub(1);
            }
            Op::SetBaseRank(_) => s.base_rank = None,
            Op::SetLatch { was, .. } => s.base_rank = was.then_some(1),
            Op::Swap { .. } => self.do_op(s, op),
            Op::SwapPiles(a, b) => s.piles.swap(a as usize, b as usize),
            Op::Shuffled(_) => {}
            Op::SetAux { slot, was, .. } => s.aux[slot as usize] = was,
        }
    }

    /// Apply `op` to `s` and record it in journal `j`.
    #[inline]
    pub(crate) fn push(&self, s: &mut State, j: &mut Vec<Op>, op: Op) {
        self.do_op(s, op);
        j.push(op);
    }

    /// Undo journal entries back to `mark`.
    #[inline]
    pub(crate) fn undo_to(&self, s: &mut State, j: &mut Vec<Op>, mark: usize) {
        while j.len() > mark {
            if let Some(op) = j.pop() {
                self.undo_op(s, op);
            }
        }
    }

    /// Shuffle `pile` deterministically with the game's play seed, recording swaps in `j`.
    pub(super) fn shuffle_pile(&self, s: &mut State, j: &mut Vec<Op>, pile: u16) {
        self.shuffle_pile_salted(s, j, pile, 0);
    }

    /// Shuffle `pile` deterministically with `salt` and the game's play seed, recording swaps.
    pub(super) fn shuffle_pile_salted(&self, s: &mut State, j: &mut Vec<Op>, pile: u16, salt: u64) {
        let mut rng = Rng::new(
            s.seed ^ salt ^ (s.redeals_used as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15),
        );
        let n = s.piles[pile as usize].len();
        if n > 1 {
            j.push(Op::Shuffled(pile));
        }
        for i in (1..n).rev() {
            let k = rng.below(i as u64 + 1) as usize;
            if k != i {
                self.push(
                    s,
                    j,
                    Op::Swap {
                        pile,
                        i: i as u16,
                        j: k as u16,
                    },
                );
            }
        }
    }
}
