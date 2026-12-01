use crate::card::Card;
use crate::game::{Board, Game, State};
use crate::rules::PileKind;

use super::Ctx;

pub(super) const K1: u64 = 0x9e37_79b9_7f4a_7c15;
pub(super) const K2: u64 = 0xc2b2_ae3d_27d4_eb4f;

#[inline]
pub(super) fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
    z = (z ^ (z >> 33)).wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    z ^ (z >> 33)
}

pub(super) const PREFIX_SEED: u128 = 0x243f_6a88_85a3_08d3_1319_8a2e_0370_7344;
pub(super) const EMPTY_PILE_HASH: u128 = {
    let hi = (PREFIX_SEED >> 64) as u64;
    let lo = PREFIX_SEED as u64;
    let m1 = {
        let mut z = hi;
        z = (z ^ (z >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
        z = (z ^ (z >> 33)).wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        z ^ (z >> 33)
    };
    let m2 = {
        let mut z = lo ^ hi.rotate_left(7);
        z = (z ^ (z >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
        z = (z ^ (z >> 33)).wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        z ^ (z >> 33)
    };
    ((m1 as u128) << 64) | m2 as u128
};

#[inline]
pub(super) fn hash_pile_fast(p: &[Card]) -> u128 {
    let mut a = PREFIX_SEED as u64;
    let mut b = (PREFIX_SEED >> 64) as u64;
    let mut chunks = p.chunks_exact(8);
    for ch in &mut chunks {
        let w = u64::from_le_bytes([
            ch[0].to_byte(),
            ch[1].to_byte(),
            ch[2].to_byte(),
            ch[3].to_byte(),
            ch[4].to_byte(),
            ch[5].to_byte(),
            ch[6].to_byte(),
            ch[7].to_byte(),
        ]);
        a = (a ^ w).wrapping_mul(K1).rotate_left(29);
        b = (b ^ w.rotate_left(17)).wrapping_mul(K2).rotate_left(31) ^ a;
    }
    let rem = chunks.remainder();
    if !rem.is_empty() {
        let mut buf = [0u8; 8];
        for (dst, &c) in buf.iter_mut().zip(rem) {
            *dst = c.to_byte();
        }
        let w = u64::from_le_bytes(buf);
        a = (a ^ w).wrapping_mul(K1).rotate_left(29);
        b = (b ^ w.rotate_left(17)).wrapping_mul(K2).rotate_left(31) ^ a;
    }
    finish_prefix(((b as u128) << 64) | a as u128, p.len())
}

#[inline]
pub(super) fn prefix_step(h: u128, c: u8) -> u128 {
    let (hi, lo) = ((h >> 64) as u64, h as u64);
    let a = (lo ^ c as u64).wrapping_mul(K1).rotate_left(29);
    let b = (hi ^ (c as u64) << 9).wrapping_mul(K2).rotate_left(31) ^ a;
    ((b as u128) << 64) | a as u128
}

#[inline]
pub(super) fn finish_prefix(h: u128, len: usize) -> u128 {
    let (hi, lo) = ((h >> 64) as u64, h as u64);
    ((mix(hi ^ len as u64) as u128) << 64) | mix(lo ^ hi.rotate_left(7) ^ len as u64) as u128
}

pub(super) struct Hasher {
    a: u64,
    b: u64,
}

impl Hasher {
    pub(super) fn new() -> Hasher {
        Hasher {
            a: 0xa409_3822_299f_31d0,
            b: 0x082e_fa98_ec4e_6c89,
        }
    }

    #[inline]
    pub(super) fn write_u128(&mut self, v: u128) {
        let (hi, lo) = ((v >> 64) as u64, v as u64);
        self.a = (self.a ^ hi).wrapping_mul(K1).rotate_left(29) ^ lo;
        self.b = (self.b ^ lo).wrapping_mul(K2).rotate_left(31) ^ hi;
    }

    #[inline]
    pub(super) fn finish(&self) -> u128 {
        ((mix(self.a) as u128) << 64) | mix(self.b ^ self.a.rotate_left(7)) as u128
    }
}

/// The keys are already hashes: use them directly.
#[derive(Clone, Copy, Default)]
pub(super) struct BuildU128;

impl std::hash::BuildHasher for BuildU128 {
    type Hasher = PassThrough;
    fn build_hasher(&self) -> PassThrough {
        PassThrough(0)
    }
}

#[derive(Default)]
pub(super) struct PassThrough(u64);

impl std::hash::Hasher for PassThrough {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.rotate_left(8) ^ b as u64;
        }
    }
    fn write_u128(&mut self, v: u128) {
        self.0 = (v as u64) ^ ((v >> 64) as u64);
    }
}

trait PileView {
    fn num_piles(&self) -> usize;
    fn pile(&self, i: usize) -> &[Card];
    fn redeals_used(&self) -> u32;
    fn base_rank(&self) -> Option<u8>;
    fn aux(&self) -> [i16; 2];
}

impl PileView for State {
    #[inline]
    fn num_piles(&self) -> usize {
        self.piles.len()
    }
    #[inline]
    fn pile(&self, i: usize) -> &[Card] {
        &self.piles[i]
    }
    #[inline]
    fn redeals_used(&self) -> u32 {
        self.redeals_used
    }
    #[inline]
    fn base_rank(&self) -> Option<u8> {
        self.base_rank
    }
    #[inline]
    fn aux(&self) -> [i16; 2] {
        self.aux
    }
}

impl PileView for Board {
    #[inline]
    fn num_piles(&self) -> usize {
        Board::num_piles(self)
    }
    #[inline]
    fn pile(&self, i: usize) -> &[Card] {
        Board::pile(self, i)
    }
    #[inline]
    fn redeals_used(&self) -> u32 {
        self.redeals_used
    }
    #[inline]
    fn base_rank(&self) -> Option<u8> {
        self.base_rank
    }
    #[inline]
    fn aux(&self) -> [i16; 2] {
        self.aux
    }
}

#[inline]
fn is_group_symmetric_view<P: PileView>(g: &Game, gi: usize, pos: &P) -> bool {
    let grp = &g.groups[gi];
    if grp.symmetric {
        return true;
    }
    if grp.symmetric_when_no_stock {
        if let Some(st) = &g.stock {
            if pos.pile(st.pile as usize).is_empty()
                && st.redeals != u32::MAX
                && pos.redeals_used() >= st.redeals
            {
                return true;
            }
        }
    }
    if grp.symmetric_when_no_redeal {
        if let Some(rd) = &g.redeal {
            if rd.times != u32::MAX && pos.redeals_used() >= rd.times {
                return true;
            }
        }
    }
    false
}

impl<'g, 'c> Ctx<'g, 'c> {
    #[inline]
    fn rehash_pile_view<P: PileView>(&mut self, pos: &P, i: usize) {
        let p = pos.pile(i);
        let ph = if p.is_empty() {
            EMPTY_PILE_HASH
        } else if self.g.pile_rules[i].sink && p.len() > 1 {
            // Only the top card and the count of a pile nothing leaves can matter.
            finish_prefix(prefix_step(PREFIX_SEED, p[p.len() - 1].to_byte()), p.len())
        } else if !self.use_prefix {
            hash_pile_fast(p)
        } else {
            if self.prefix.is_empty() {
                self.prefix = vec![vec![PREFIX_SEED]; self.g.num_piles()];
            }
            let pre = &mut self.prefix[i];
            pre.truncate(p.len() + 1);
            while pre.len() <= p.len() {
                let h = prefix_step(*pre.last().unwrap(), p[pre.len() - 1].to_byte());
                pre.push(h);
            }
            finish_prefix(pre[p.len()], p.len())
        };
        self.pile_hashes[i] = ph;
        self.pile_hash_valid[i] = true;
    }

    fn hash_view<P: PileView>(&mut self, pos: &P) -> u128 {
        if self.all_dirty {
            for i in 0..pos.num_piles() {
                if !self.pile_hash_valid[i] {
                    self.rehash_pile_view(pos, i);
                }
            }
            self.all_dirty = false;
            self.dirty_piles.clear();
        } else if !self.dirty_piles.is_empty() {
            let mut dirty = std::mem::take(&mut self.dirty_piles);
            for &p in &dirty {
                let i = p as usize;
                if !self.pile_hash_valid[i] {
                    self.rehash_pile_view(pos, i);
                }
            }
            dirty.clear();
            self.dirty_piles = dirty;
        }
        let g = self.g;
        let mut h = Hasher::new();
        for (gi, gr) in g.groups.iter().enumerate() {
            if g.free_draw1_talon && matches!(gr.kind, PileKind::Stock | PileKind::Waste) {
                continue;
            }
            let r = gr.start as usize..(gr.start + gr.count) as usize;
            if is_group_symmetric_view(g, gi, pos) && gr.count > 1 {
                let mut sum = 0u128;
                for &ph in &self.pile_hashes[r] {
                    sum = sum.wrapping_add(ph);
                }
                h.write_u128(sum);
            } else if !gr.sym_classes.is_empty() {
                for cls in &gr.sym_classes {
                    if cls.len() > 1 {
                        let mut sum = 0u128;
                        for &p in cls {
                            sum = sum.wrapping_add(self.pile_hashes[p as usize]);
                        }
                        h.write_u128(sum);
                    } else {
                        h.write_u128(self.pile_hashes[cls[0] as usize]);
                    }
                }
            } else {
                for &ph in &self.pile_hashes[r] {
                    h.write_u128(ph);
                }
            }
            h.write_u128(0x5eed);
        }
        if g.free_draw1_talon {
            // Order and stock/waste split do not affect reachability: hash as a face multiset.
            let sp = g.stock.as_ref().unwrap().pile as usize;
            let wp = g.waste.unwrap() as usize;
            let mut sum = 0u128;
            for &c in pos.pile(sp).iter().chain(pos.pile(wp).iter()) {
                sum = sum.wrapping_add(prefix_step(PREFIX_SEED, c.face()));
            }
            h.write_u128(sum);
            h.write_u128((pos.pile(sp).len() + pos.pile(wp).len()) as u128);
        }
        h.write_u128(pos.redeals_used() as u128);
        h.write_u128(pos.base_rank().unwrap_or(0) as u128);
        if self.g.uses_aux() {
            let aux = pos.aux();
            h.write_u128(((aux[0] as u16 as u128) << 16) | aux[1] as u16 as u128);
        }
        h.finish()
    }

    pub(super) fn hash(&mut self, s: &State) -> u128 {
        self.hash_view(s)
    }

    #[allow(dead_code)]
    pub(super) fn hash_board(&mut self, board: &Board) -> u128 {
        self.hash_view(board)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets;
    use crate::solver::{SolveOptions, Stop};

    #[test]
    fn hash_matches_hash_board_across_presets() {
        for preset in [
            presets::freecell(),
            presets::klondike1(),
            presets::canfield(),
            presets::spider(4),
        ] {
            let g = Game::new(preset).unwrap();
            let s = g.deal(7);
            let b = Board::from_state(&s);
            let opts = SolveOptions::default();

            let mut c1 = Ctx::new(&g, &opts, Stop::none());
            let mut c2 = Ctx::new(&g, &opts, Stop::none());
            assert_eq!(c1.hash(&s), c2.hash_board(&b), "game={}", g.name());

            c1.use_prefix = false;
            c2.use_prefix = false;
            c1.forget_all();
            c2.forget_all();
            assert_eq!(c1.hash(&s), c2.hash_board(&b), "game={} fast", g.name());
        }
    }
}
