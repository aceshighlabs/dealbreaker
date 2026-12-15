use crate::card::Card;
use crate::game::{Game, State};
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
pub(super) fn hash_pile_rank_only(p: &[Card]) -> u128 {
    let mut a = PREFIX_SEED as u64;
    let mut b = (PREFIX_SEED >> 64) as u64;
    let mut chunks = p.chunks_exact(8);
    for ch in &mut chunks {
        let w = u64::from_le_bytes([
            ch[0].rank_only_byte(),
            ch[1].rank_only_byte(),
            ch[2].rank_only_byte(),
            ch[3].rank_only_byte(),
            ch[4].rank_only_byte(),
            ch[5].rank_only_byte(),
            ch[6].rank_only_byte(),
            ch[7].rank_only_byte(),
        ]);
        a = (a ^ w).wrapping_mul(K1).rotate_left(29);
        b = (b ^ w.rotate_left(17)).wrapping_mul(K2).rotate_left(31) ^ a;
    }
    let rem = chunks.remainder();
    if !rem.is_empty() {
        let mut buf = [0u8; 8];
        for (dst, &c) in buf.iter_mut().zip(rem) {
            *dst = c.rank_only_byte();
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

#[inline]
fn is_group_symmetric(g: &Game, gi: usize, s: &State) -> bool {
    let grp = &g.groups[gi];
    if grp.symmetric {
        return true;
    }
    if grp.symmetric_when_no_stock {
        if let Some(st) = &g.stock {
            if s.piles[st.pile as usize].is_empty()
                && st.redeals != u32::MAX
                && s.redeals_used >= st.redeals
            {
                return true;
            }
        }
    }
    if grp.symmetric_when_no_redeal {
        if let Some(rd) = &g.redeal {
            if rd.times != u32::MAX && s.redeals_used >= rd.times {
                return true;
            }
        }
    }
    false
}

impl<'g, 'c> Ctx<'g, 'c> {
    #[inline]
    fn is_suit_agnostic(&self, s: &State) -> bool {
        self.g.suit_agnostic
            && self
                .g
                .suit_agnostic_req_nonempty
                .iter()
                .all(|&p| !s.piles[p as usize].is_empty())
    }

    #[inline]
    fn rehash_pile(&mut self, s: &State, i: usize) {
        let p = &s.piles[i];
        let rank_only = self.is_suit_agnostic(s);
        let card_byte = |c: Card| {
            if rank_only {
                c.rank_only_byte()
            } else {
                c.to_byte()
            }
        };
        let ph = if p.is_empty() {
            EMPTY_PILE_HASH
        } else if self.g.pile_rules[i].sink && p.len() > 1 {
            // Only the top card and the count of a pile nothing leaves can matter.
            finish_prefix(prefix_step(PREFIX_SEED, card_byte(p[p.len() - 1])), p.len())
        } else if !self.use_prefix {
            if rank_only {
                hash_pile_rank_only(p)
            } else {
                hash_pile_fast(p)
            }
        } else {
            if self.prefix.is_empty() {
                self.prefix = vec![vec![PREFIX_SEED]; self.g.num_piles()];
            }
            let pre = &mut self.prefix[i];
            pre.truncate(p.len() + 1);
            while pre.len() <= p.len() {
                let prev = pre.last().copied().unwrap_or(PREFIX_SEED);
                let h = prefix_step(prev, card_byte(p[pre.len() - 1]));
                pre.push(h);
            }
            finish_prefix(pre[p.len()], p.len())
        };
        self.pile_hashes[i] = ph;
        self.pile_hash_valid[i] = true;
    }

    pub(super) fn hash(&mut self, s: &State) -> u128 {
        if self.all_dirty {
            for i in 0..s.piles.len() {
                if !self.pile_hash_valid[i] {
                    self.rehash_pile(s, i);
                }
            }
            self.all_dirty = false;
            self.dirty_piles.clear();
        } else if !self.dirty_piles.is_empty() {
            let mut dirty = std::mem::take(&mut self.dirty_piles);
            for &p in &dirty {
                let i = p as usize;
                if !self.pile_hash_valid[i] {
                    self.rehash_pile(s, i);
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
            if is_group_symmetric(g, gi, s) && gr.count > 1 {
                let mut sum = 0u128;
                for &ph in &self.pile_hashes[r] {
                    sum = sum.wrapping_add(ph);
                }
                h.write_u128(sum);
            } else if gr.row_symmetric {
                let cols = gr.columns.unwrap_or(1) as usize;
                let rows = gr.count as usize / cols;
                let mut sum = 0u128;
                for row in 0..rows {
                    let mut rh = Hasher::new();
                    let rs = gr.start as usize + row * cols;
                    for &ph in &self.pile_hashes[rs..rs + cols] {
                        rh.write_u128(ph);
                    }
                    sum = sum.wrapping_add(rh.finish());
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
            if let (Some(st), Some(wp)) = (g.stock.as_ref(), g.waste) {
                let sp = st.pile as usize;
                let wp = wp as usize;
                let mut sum = 0u128;
                let rank_only = self.is_suit_agnostic(s);
                for &c in s.piles[sp].iter().chain(s.piles[wp].iter()) {
                    let b = if rank_only {
                        if c.is_joker() {
                            crate::card::JOKER
                        } else {
                            c.rank()
                        }
                    } else {
                        c.face()
                    };
                    sum = sum.wrapping_add(prefix_step(PREFIX_SEED, b));
                }
                h.write_u128(sum);
                h.write_u128((s.piles[sp].len() + s.piles[wp].len()) as u128);
            }
        }
        h.write_u128(s.redeals_used as u128);
        h.write_u128(s.base_rank.unwrap_or(0) as u128);
        if self.g.uses_aux() {
            let aux = s.aux;
            h.write_u128(((aux[0] as u16 as u128) << 16) | aux[1] as u16 as u128);
        }
        h.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets;
    use crate::solver::{SolveOptions, Stop};

    #[test]
    fn incremental_and_full_hashes_match_across_presets() {
        for preset in [
            presets::freecell(),
            presets::klondike1(),
            presets::canfield(),
            presets::spider(4),
        ] {
            let g = Game::new(preset).unwrap();
            let s = g.deal(7);
            let opts = SolveOptions::default();

            for use_prefix in [true, false] {
                let mut c1 = Ctx::new(&g, &opts, Stop::none());
                let mut c2 = Ctx::new(&g, &opts, Stop::none());
                c1.use_prefix = use_prefix;
                c2.use_prefix = use_prefix;
                let h1 = c1.hash(&s);
                let h2 = c2.hash(&s);
                assert_eq!(h1, h2, "game={} use_prefix={use_prefix}", g.name());
                c1.forget_all();
                assert_eq!(
                    c1.hash(&s),
                    h2,
                    "rehash game={} use_prefix={use_prefix}",
                    g.name()
                );
            }
        }
    }
}
