//! Flat slab-backed board representation for fast, low-allocation position snapshots.

use crate::card::Card;

use super::State;

/// Span of a single pile inside [`Board::cards`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct PileSpan {
    start: u32,
    len: u16,
    cap: u16,
}

/// A position stored in a single contiguous card buffer with O(1) pile slice access.
///
/// Unlike [`State`], which holds one heap-allocated `Vec<Card>` per pile, `Board` packs all piles
/// into a single `Vec<Card>` plus a compact span table. This cuts per-position allocations from
/// `1 + num_piles` down to 2 (or 0 when reused via [`Board::sync_from_state`]).
#[derive(Debug)]
pub(crate) struct Board {
    cards: Vec<Card>,
    spans: Vec<PileSpan>,
    pub redeals_used: u32,
    pub base_rank: Option<u8>,
    pub seed: u64,
    pub aux: [i16; 2],
}

impl Clone for Board {
    fn clone(&self) -> Self {
        Self {
            cards: self.cards.clone(),
            spans: self.spans.clone(),
            redeals_used: self.redeals_used,
            base_rank: self.base_rank,
            seed: self.seed,
            aux: self.aux,
        }
    }

    fn clone_from(&mut self, source: &Self) {
        self.cards.clear();
        self.cards.extend_from_slice(&source.cards);
        self.spans.clear();
        self.spans.extend_from_slice(&source.spans);
        self.redeals_used = source.redeals_used;
        self.base_rank = source.base_rank;
        self.seed = source.seed;
        self.aux = source.aux;
    }
}

impl PartialEq for Board {
    fn eq(&self, other: &Self) -> bool {
        if self.num_piles() != other.num_piles()
            || self.redeals_used != other.redeals_used
            || self.base_rank != other.base_rank
            || self.seed != other.seed
            || self.aux != other.aux
        {
            return false;
        }
        (0..self.num_piles()).all(|p| self.pile(p) == other.pile(p))
    }
}

impl Eq for Board {}

impl Board {
    /// Pack a [`State`] into a flat slab-backed `Board`.
    pub(crate) fn from_state(s: &State) -> Self {
        let total: usize = s.piles.iter().map(Vec::len).sum();
        let mut board = Self {
            cards: Vec::with_capacity(total),
            spans: Vec::with_capacity(s.piles.len()),
            redeals_used: s.redeals_used,
            base_rank: s.base_rank,
            seed: s.seed,
            aux: s.aux,
        };
        board.sync_from_state(s);
        board
    }

    /// Convert this `Board` into a standalone [`State`].
    #[allow(dead_code)]
    pub(crate) fn to_state(&self) -> State {
        let piles = (0..self.num_piles())
            .map(|p| self.pile(p).to_vec())
            .collect();
        State {
            piles,
            redeals_used: self.redeals_used,
            base_rank: self.base_rank,
            seed: self.seed,
            aux: self.aux,
        }
    }

    /// Overwrite `self` in place from `s`, reusing existing buffer capacities.
    pub(crate) fn sync_from_state(&mut self, s: &State) {
        self.cards.clear();
        self.spans.clear();
        let total: usize = s.piles.iter().map(Vec::len).sum();
        if self.cards.capacity() < total {
            self.cards.reserve(total - self.cards.capacity());
        }
        if self.spans.capacity() < s.piles.len() {
            self.spans.reserve(s.piles.len() - self.spans.capacity());
        }
        for p in &s.piles {
            let start = u32::try_from(self.cards.len()).expect("board card count fits in u32");
            let len = u16::try_from(p.len()).expect("pile length fits in u16");
            self.cards.extend_from_slice(p);
            self.spans.push(PileSpan {
                start,
                len,
                cap: len,
            });
        }
        self.redeals_used = s.redeals_used;
        self.base_rank = s.base_rank;
        self.seed = s.seed;
        self.aux = s.aux;
    }

    /// Copy this `Board` back into an existing [`State`], reusing its pile `Vec` capacities.
    pub(crate) fn sync_to_state(&self, s: &mut State) {
        let n = self.num_piles();
        s.piles.resize_with(n, Vec::new);
        for (p, dst) in s.piles.iter_mut().enumerate() {
            dst.clear();
            dst.extend_from_slice(self.pile(p));
        }
        s.redeals_used = self.redeals_used;
        s.base_rank = self.base_rank;
        s.seed = self.seed;
        s.aux = self.aux;
    }

    /// O(1) slice of the cards on pile `p`, bottom first.
    #[inline]
    pub(crate) fn pile(&self, p: usize) -> &[Card] {
        let sp = self.spans[p];
        let start = sp.start as usize;
        &self.cards[start..start + sp.len as usize]
    }

    /// Number of cards on pile `p`.
    #[inline]
    #[allow(dead_code)]
    pub(crate) fn pile_len(&self, p: usize) -> usize {
        self.spans[p].len as usize
    }

    /// Top card of pile `p`, or `None` if empty.
    #[inline]
    #[allow(dead_code)]
    pub(crate) fn top(&self, p: usize) -> Option<Card> {
        let sp = self.spans[p];
        if sp.len == 0 {
            None
        } else {
            Some(self.cards[sp.start as usize + sp.len as usize - 1])
        }
    }

    /// True if pile `p` holds no cards.
    #[inline]
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self, p: usize) -> bool {
        self.spans[p].len == 0
    }

    /// Total number of piles on the board.
    #[inline]
    pub(crate) fn num_piles(&self) -> usize {
        self.spans.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::{Card, Suit};
    use crate::game::Game;
    use crate::presets;

    fn sample_state() -> State {
        State {
            piles: vec![
                vec![
                    Card::new(Suit::Spades, 1).down(),
                    Card::new(Suit::Hearts, 7),
                ],
                vec![],
                vec![Card::new(Suit::Clubs, 13), Card::joker()],
            ],
            redeals_used: 2,
            base_rank: Some(5),
            seed: 0xdead_beef_cafe_babe,
            aux: [12, -3],
        }
    }

    #[test]
    fn from_state_and_to_state_round_trip() {
        let s = sample_state();
        let b = Board::from_state(&s);
        assert_eq!(b.num_piles(), 3);
        assert_eq!(b.redeals_used, 2);
        assert_eq!(b.base_rank, Some(5));
        assert_eq!(b.seed, 0xdead_beef_cafe_babe);
        assert_eq!(b.aux, [12, -3]);
        assert_eq!(b.to_state(), s);

        let g = Game::new(presets::klondike1()).unwrap();
        let deal = g.deal(42);
        let kb = Board::from_state(&deal);
        assert_eq!(kb.to_state(), deal);
    }

    #[test]
    fn pile_len_top_and_is_empty() {
        let s = sample_state();
        let b = Board::from_state(&s);

        assert_eq!(b.pile_len(0), 2);
        assert!(!b.is_empty(0));
        assert_eq!(
            b.pile(0),
            &[
                Card::new(Suit::Spades, 1).down(),
                Card::new(Suit::Hearts, 7)
            ]
        );
        assert_eq!(b.top(0), Some(Card::new(Suit::Hearts, 7)));

        assert_eq!(b.pile_len(1), 0);
        assert!(b.is_empty(1));
        assert_eq!(b.pile(1), &[]);
        assert_eq!(b.top(1), None);

        assert_eq!(b.pile_len(2), 2);
        assert!(!b.is_empty(2));
        assert_eq!(b.top(2), Some(Card::joker()));
    }

    #[test]
    fn sync_from_state_and_sync_to_state() {
        let s1 = sample_state();
        let mut b = Board::from_state(&s1);

        let s2 = State {
            piles: vec![
                vec![Card::new(Suit::Diamonds, 10)],
                vec![Card::new(Suit::Clubs, 2), Card::new(Suit::Hearts, 3)],
                vec![],
                vec![Card::joker().down()],
            ],
            redeals_used: 0,
            base_rank: None,
            seed: 99,
            aux: [-1, 42],
        };

        b.sync_from_state(&s2);
        assert_eq!(b.num_piles(), 4);
        assert_eq!(b.to_state(), s2);

        let mut target = s1.clone();
        b.sync_to_state(&mut target);
        assert_eq!(target, s2);

        // Syncing back to fewer piles truncates `target.piles` cleanly.
        let b1 = Board::from_state(&s1);
        b1.sync_to_state(&mut target);
        assert_eq!(target, s1);
    }
}
