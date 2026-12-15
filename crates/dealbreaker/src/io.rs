//! Positions as data: a JSON-friendly form, validation, and well-known deal numbering.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::card::{Card, Suit};
use crate::game::{Game, State};

/// A position keyed by group name. Each group is a list of piles, each pile a list of cards
/// bottom first, written like `"AS"`, `"10H"` or `"~KC"` (face down).
///
/// ```json
/// { "piles": { "tableau": [["~5H", "KS"], ["QD"]], "foundation": [[], [], [], []] } }
/// ```
///
/// Groups left out are empty.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct StateData {
    pub piles: BTreeMap<String, Vec<Vec<String>>>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub redeals_used: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_rank: Option<u8>,
    /// Seed for shuffles during play (shuffling redeals). Part of the deal.
    #[serde(default, skip_serializing_if = "is_zero64")]
    pub seed: u64,
    /// The counters of games with counter rules. Left out, they start at the game's initial
    /// values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aux: Option<[i16; 2]>,
}

fn is_zero64(n: &u64) -> bool {
    *n == 0
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// A position that doesn't fit the game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateError(pub String);

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid position: {}", self.0)
    }
}

impl std::error::Error for StateError {}

impl Game {
    pub fn state_to_data(&self, s: &State) -> StateData {
        let mut piles = BTreeMap::new();
        for g in self.groups.iter().filter(|g| !g.hidden) {
            let v: Vec<Vec<String>> = g
                .piles()
                .map(|p| s.piles[p as usize].iter().map(|c| c.to_string()).collect())
                .collect();
            piles.insert(g.name.clone(), v);
        }
        StateData {
            piles,
            redeals_used: s.redeals_used,
            base_rank: s.base_rank,
            seed: s.seed,
            aux: self.uses_aux().then_some(s.aux),
        }
    }

    pub fn state_from_data(&self, d: &StateData) -> Result<State, StateError> {
        let mut s = State {
            piles: vec![Vec::new(); self.num_piles()],
            redeals_used: d.redeals_used,
            base_rank: d.base_rank,
            seed: d.seed,
            aux: d.aux.unwrap_or(self.aux_initial),
        };
        for (name, piles) in &d.piles {
            let g = self
                .groups
                .iter()
                .find(|g| &g.name == name && !g.hidden)
                .ok_or_else(|| StateError(format!("no group named {name:?}")))?;
            if piles.len() > g.count as usize {
                return Err(StateError(format!(
                    "{name:?} has {} piles, not {}",
                    g.count,
                    piles.len()
                )));
            }
            for (i, pile) in piles.iter().enumerate() {
                for c in pile {
                    let card: Card = c.parse().map_err(|e| StateError(format!("{e}")))?;
                    s.piles[g.start as usize + i].push(card);
                }
            }
        }
        self.validate(&s)?;
        Ok(s)
    }

    /// Parse a position for [`crate::hint()`], allowing `"?"` or `"~?"` for unknown face-down cards.
    ///
    /// Concrete cards must form a valid subset of the game's pack and the number of `"?"` slots
    /// must match the remaining unseen cards. Unknown slots are filled face down with the
    /// remaining unseen cards in deterministic order so [`crate::hint()`] can shuffle them across
    /// all face-down slots. Use [`Game::state_from_data`] when every card must be known (for
    /// [`crate::solve`] and [`crate::maximize`]).
    pub fn hint_state_from_data(&self, d: &StateData) -> Result<State, StateError> {
        let mut s = State {
            piles: vec![Vec::new(); self.num_piles()],
            redeals_used: d.redeals_used,
            base_rank: d.base_rank,
            seed: d.seed,
            aux: d.aux.unwrap_or(self.aux_initial),
        };
        let mut unknown_slots: Vec<(usize, usize)> = Vec::new();
        let mut concrete: Vec<Card> = Vec::new();
        for (name, piles) in &d.piles {
            let g = self
                .groups
                .iter()
                .find(|g| &g.name == name && !g.hidden)
                .ok_or_else(|| StateError(format!("no group named {name:?}")))?;
            if piles.len() > g.count as usize {
                return Err(StateError(format!(
                    "{name:?} has {} piles, not {}",
                    g.count,
                    piles.len()
                )));
            }
            for (i, pile) in piles.iter().enumerate() {
                let p = g.start as usize + i;
                for c in pile {
                    let t = c.trim();
                    if t == "?" || t == "~?" {
                        let idx = s.piles[p].len();
                        unknown_slots.push((p, idx));
                        s.piles[p].push(Card::from_face(0).down());
                    } else {
                        let card: Card = c.parse().map_err(|e| StateError(format!("{e}")))?;
                        concrete.push(card.up());
                        s.piles[p].push(card);
                    }
                }
            }
        }
        if !unknown_slots.is_empty() {
            let mut want = self.pack_cards();
            want.sort();
            concrete.sort();
            let extra = diff(&concrete, &want);
            if !extra.is_empty() {
                let names: Vec<String> = extra.iter().map(|c| c.to_string()).collect();
                return Err(StateError(format!(
                    "cards don't match the pack (extra: [{}])",
                    names.join(" ")
                )));
            }
            let remaining = diff(&want, &concrete);
            if remaining.len() != unknown_slots.len() {
                return Err(StateError(format!(
                    "found {} unknown \"?\" card(s), expected {} to complete the pack",
                    unknown_slots.len(),
                    remaining.len()
                )));
            }
            for ((p, idx), card) in unknown_slots.into_iter().zip(remaining) {
                s.piles[p][idx] = card.down();
            }
        }
        self.validate(&s)?;
        Ok(s)
    }

    /// Check a position holds exactly the game's pack, in piles of legal sizes.
    pub fn validate(&self, s: &State) -> Result<(), StateError> {
        if let Some(r) = s.base_rank {
            if !(1..=13).contains(&r) {
                return Err(StateError(format!("base_rank {r} is not 1..=13")));
            }
        }
        if matches!(self.win, crate::game::Win::TargetCard { .. }) && !(0..52).contains(&s.aux[0]) {
            return Err(StateError(format!(
                "target card face {} is not 0..52",
                s.aux[0]
            )));
        }
        if s.piles.len() != self.num_piles() {
            return Err(StateError(format!(
                "{} piles, expected {}",
                s.piles.len(),
                self.num_piles()
            )));
        }
        let mut want = self.pack_cards();
        let mut got: Vec<Card> = s.piles.iter().flatten().map(|c| c.up()).collect();
        want.sort();
        got.sort();
        if want != got {
            let missing: Vec<String> = diff(&want, &got).iter().map(|c| c.to_string()).collect();
            let extra: Vec<String> = diff(&got, &want).iter().map(|c| c.to_string()).collect();
            return Err(StateError(format!(
                "cards don't match the pack (missing: [{}], extra: [{}])",
                missing.join(" "),
                extra.join(" ")
            )));
        }
        for (p, pile) in s.piles.iter().enumerate() {
            let gi = self.pile_group[p] as usize;
            let gname = self.groups[gi].name.as_str();
            let dealt_to = self.groups[gi].kind == crate::rules::PileKind::Stock
                || self.rules().deal.iter().any(|d| d.to == gname)
                || self
                    .rules()
                    .stock
                    .as_ref()
                    .is_some_and(|st| st.to == gname || st.final_to.as_deref() == Some(gname));
            if (!dealt_to && pile.len() > self.rule(p as u16).max_cards as usize)
                || pile.len() > 255
            {
                return Err(StateError(format!(
                    "{} holds too many cards",
                    self.pile_ref(p as u16)
                )));
            }
        }
        Ok(())
    }

    pub fn state_from_json(&self, json: &str) -> Result<State, StateError> {
        let d: StateData = serde_json::from_str(json).map_err(|e| StateError(e.to_string()))?;
        self.state_from_data(&d)
    }

    /// JSON form of [`Game::hint_state_from_data`].
    pub fn hint_state_from_json(&self, json: &str) -> Result<State, StateError> {
        let d: StateData = serde_json::from_str(json).map_err(|e| StateError(e.to_string()))?;
        self.hint_state_from_data(&d)
    }

    pub fn state_to_json(&self, s: &State) -> String {
        serde_json::to_string_pretty(&self.state_to_data(s)).expect("state serializes")
    }
}

/// Cards in `a` not matched in `b` (both sorted).
fn diff(a: &[Card], b: &[Card]) -> Vec<Card> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() {
        if j < b.len() && a[i] == b[j] {
            i += 1;
            j += 1;
        } else if j < b.len() && b[j] < a[i] {
            j += 1;
        } else {
            out.push(a[i]);
            i += 1;
        }
    }
    out
}

/// The card order of Microsoft FreeCell deal `n` (1 to 2³¹−1, the numbering every FreeCell
/// program shares). Dealt in rows of eight, as [`crate::presets::freecell`] deals with
/// [`Game::deal_ordered`].
pub fn microsoft_deal(n: u32) -> Vec<Card> {
    let mut seed = n;
    let mut rnd = || {
        seed = seed.wrapping_mul(214_013).wrapping_add(2_531_011) & 0x7fff_ffff;
        seed >> 16
    };
    let mut t: Vec<u32> = (0..52).map(|i| 51 - i).collect();
    for i in 0..51 {
        let j = 51 - (rnd() % (52 - i as u32)) as usize;
        t.swap(i, j);
    }
    t.into_iter()
        .map(|c| Card::new(Suit::from_index((c % 4) as u8), (c / 4 + 1) as u8))
        .collect()
}

/// Standard C++11 `std::mt19937` (32-bit Mersenne Twister) PRNG for portable seed compatibility
/// with external solitaire benchmarks.
#[derive(Clone, Debug)]
pub struct Mt19937 {
    mt: [u32; 624],
    index: usize,
}

impl Mt19937 {
    /// Seed the generator identically to C++11 `std::mt19937(seed)`.
    pub fn new(seed: u32) -> Self {
        let mut mt = [0u32; 624];
        mt[0] = seed;
        for i in 1..624 {
            let prev = mt[i - 1];
            mt[i] = 1_812_433_253u32
                .wrapping_mul(prev ^ (prev >> 30))
                .wrapping_add(i as u32);
        }
        Self { mt, index: 624 }
    }

    fn twist(&mut self) {
        const N: usize = 624;
        const M: usize = 397;
        const MATRIX_A: u32 = 0x9908_b0df;
        const UPPER_MASK: u32 = 0x8000_0000;
        const LOWER_MASK: u32 = 0x7fff_ffff;
        for i in 0..N {
            let y = (self.mt[i] & UPPER_MASK) | (self.mt[(i + 1) % N] & LOWER_MASK);
            self.mt[i] = self.mt[(i + M) % N] ^ (y >> 1);
            if y & 1 != 0 {
                self.mt[i] ^= MATRIX_A;
            }
        }
        self.index = 0;
    }

    /// Generate the next 32-bit unsigned integer.
    pub fn next_u32(&mut self) -> u32 {
        if self.index >= 624 {
            self.twist();
        }
        let mut y = self.mt[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }

    /// Uniform integer in `0..=bound` using unbiased modulo rejection sampling.
    pub fn gen_range_inclusive(&mut self, bound: u32) -> u32 {
        if bound == u32::MAX {
            return self.next_u32();
        }
        let range = bound + 1;
        let limit = u32::MAX - (u32::MAX % range);
        loop {
            let v = self.next_u32();
            if v < limit {
                return v % range;
            }
        }
    }

    /// Reverse Fisher-Yates shuffle driven by [`Self::gen_range_inclusive`].
    ///
    /// Note: `Mt19937` itself matches the C++11 `std::mt19937` 32-bit sequence, while
    /// `std::shuffle` / `std::uniform_int_distribution` implementations vary across C++
    /// standard libraries (`libstdc++` vs `libc++`).
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.gen_range_inclusive(i as u32) as usize;
            items.swap(i, j);
        }
    }
}

/// Produce a standard 52-card deck shuffled with [`Mt19937::new`]`(seed)` + [`Mt19937::shuffle`],
/// ready to pass to [`Game::deal_ordered`].
pub fn mt19937_deal(seed: u32) -> Vec<Card> {
    let mut deck = Vec::with_capacity(52);
    for suit_idx in 0..4u8 {
        let suit = Suit::from_index(suit_idx);
        for rank in 1..=13u8 {
            deck.push(Card::new(suit, rank));
        }
    }
    let mut rng = Mt19937::new(seed);
    rng.shuffle(&mut deck);
    deck
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets;

    #[test]
    fn state_validation_errors() {
        let g = Game::new(presets::freecell()).unwrap();
        let mut s = g.deal(1);
        s.piles.pop();
        let err = g.validate(&s).unwrap_err();
        assert!(err.to_string().contains("expected"), "{err}");

        let mut d = g.state_to_data(&g.deal(1));
        d.piles.insert("bogus".into(), vec![]);
        let err = g.state_from_data(&d).unwrap_err();
        assert!(err.0.contains("no group"), "{err}");

        let mut d = g.state_to_data(&g.deal(1));
        d.piles.get_mut("cell").unwrap().push(vec![]);
        let err = g.state_from_data(&d).unwrap_err();
        assert!(err.0.contains("4 piles"), "{err}");

        let g_klondike = Game::new(presets::klondike1()).unwrap();
        let mut s_k = g_klondike.deal(1);
        let top = s_k.piles[g_klondike.pile_index("stock", 0).unwrap() as usize]
            .pop()
            .unwrap();
        s_k.piles[g_klondike.pile_index("foundation", 0).unwrap() as usize].push(top);
        // Move all 24 stock cards? Easier: check freecell cell max_cards = 1.
        let mut s_fc = g.deal(1);
        let c0 = s_fc.piles[g.pile_index("tableau", 0).unwrap() as usize]
            .pop()
            .unwrap();
        let c1 = s_fc.piles[g.pile_index("tableau", 0).unwrap() as usize]
            .pop()
            .unwrap();
        let cell0 = g.pile_index("cell", 0).unwrap() as usize;
        s_fc.piles[cell0].push(c0);
        s_fc.piles[cell0].push(c1);
        let err = g.validate(&s_fc).unwrap_err();
        assert!(err.0.contains("too many cards"), "{err}");
    }

    #[test]
    fn state_from_json_rejects_bad_json() {
        let g = Game::new(presets::freecell()).unwrap();
        assert!(g.state_from_json("{bad").is_err());
    }

    #[test]
    fn hint_state_accepts_unknown_placeholders_and_state_rejects_them() {
        let g = Game::new(presets::klondike1()).unwrap();
        let deal = g.deal(2);
        let mut data = g.state_to_data(&deal);
        // Replace every face-down card with "?" or "~?".
        let mut alt = false;
        for piles in data.piles.values_mut() {
            for pile in piles {
                for card in pile {
                    if card.starts_with('~') {
                        *card = if alt { "~?".into() } else { "?".into() };
                        alt = !alt;
                    }
                }
            }
        }
        // Strict state_from_data rejects "?" so solve()/maximize() never fabricate hidden cards.
        assert!(g.state_from_data(&data).is_err());

        // hint_state_from_data fills unseen cards deterministically and passes validate().
        let s1 = g.hint_state_from_data(&data).unwrap();
        let s2 = g.hint_state_from_data(&data).unwrap();
        assert_eq!(s1, s2);
        assert!(g.validate(&s1).is_ok());

        // Wrong number of "?" slots is rejected.
        let mut bad_count = data.clone();
        bad_count.piles.get_mut("stock").unwrap()[0].pop();
        let err = g.hint_state_from_data(&bad_count).unwrap_err();
        assert!(err.0.contains("unknown \"?\""), "{err}");

        // Duplicate visible card alongside "?" is rejected.
        let mut dup = data.clone();
        let first_vis = dup.piles["tableau"][0][0].clone();
        dup.piles.get_mut("stock").unwrap()[0][0] = first_vis;
        let err = g.hint_state_from_data(&dup).unwrap_err();
        assert!(err.0.contains("extra"), "{err}");
    }

    #[test]
    fn mt19937_matches_cpp11_standard_vector_and_deals_valid_pack() {
        // C++11 [rand.predef]: the 10,000th invocation of std::mt19937(5489) must be 4123659995.
        let mut rng = Mt19937::new(5489);
        let mut val = 0u32;
        for _ in 0..10_000 {
            val = rng.next_u32();
        }
        assert_eq!(val, 4_123_659_995);

        // mt19937_deal produces a valid 52-card deck compatible with deal_ordered.
        let deck = mt19937_deal(42);
        assert_eq!(deck.len(), 52);
        let g = Game::new(presets::klondike1()).unwrap();
        let state = g.deal_ordered(&deck).unwrap();
        assert!(g.validate(&state).is_ok());
    }
}
