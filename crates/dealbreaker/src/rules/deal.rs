//! Opening deal rules.

use serde::{Deserialize, Serialize};

use super::{is_false, is_true, is_zero_u16, yes};

/// One step of the opening deal.
///
/// Cards come off the shuffled pack in order. With `count` or `counts`, they are dealt in rows:
/// one card to each selected pile, then the next row, as a person would deal them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct DealStep {
    /// Target group.
    pub to: String,
    /// Piles of the group to deal to (indices). Default: all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub piles: Option<Vec<u16>>,
    /// Cards to each selected pile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u16>,
    /// Cards to each selected pile, per pile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counts: Option<Vec<u16>>,
    /// Deal every remaining card, round-robin over the selected piles.
    #[serde(default, skip_serializing_if = "is_false")]
    pub rest: bool,
    /// Take every card of these ranks out of the pack and put one on each selected pile in
    /// turn (Beleaguered Castle's aces).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ranks: Option<Vec<u8>>,
    /// With `ranks` (and no `count`): take at most this many matching cards in total instead of
    /// all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u16>,
    /// Face up (default) or face down.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub face_up: bool,
    /// Cards of these ranks met while dealing this step are passed over and put at the bottom of
    /// the pack instead (Doublets' kings).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skip_ranks: Vec<u8>,
    /// After dealing, move each pile's kings to its bottom, keeping their order (Baker's Dozen).
    #[serde(default, skip_serializing_if = "is_false")]
    pub kings_to_bottom: bool,
    /// With `one_each`: each card taken must be of the colour opposite to the one before
    /// (Colours: a 2 and a 4 of one colour, a 3 and a 5 of the other).
    #[serde(default, skip_serializing_if = "is_false")]
    pub alternate_colors: bool,
    /// With `divert_ranks` or `auto_foundation`: a card sent to a foundation does not use up its
    /// turn; the same pile gets the next card instead (Dieppe: cards go to the foundations until
    /// one does not fit, and that one goes to the row).
    #[serde(default, skip_serializing_if = "is_false")]
    pub retry_after_divert: bool,
    /// With `ranks`: take only the first card of each listed rank, in the listed order
    /// (Calculation's A, 2, 3, 4).
    #[serde(default, skip_serializing_if = "is_false")]
    pub one_each: bool,
    /// After this step, take every card of these ranks off the table and put them on this
    /// step's group (Montana: deal all 52, then remove the aces to leave gaps).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collect: Option<Vec<u8>>,
    /// The first card this step deals sets the base rank for [`super::EmptyRule::DealtBase`].
    #[serde(default, skip_serializing_if = "is_false")]
    pub set_base: bool,
    /// Take every remaining card of the dealt base rank out of the pack and put one on each
    /// selected pile in turn (requires an earlier step with `set_base`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub of_base: bool,
    /// Pull one card of each suit (in pack suit order) from the deck per round (repeated `count`
    /// times, default 1), placing them on the selected piles in turn.
    #[serde(default, skip_serializing_if = "is_false")]
    pub one_per_suit: bool,
    /// With `rest`: deal sequentially into each selected pile, advancing to the next pile whenever
    /// a card of this rank is dealt to a non-empty pile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_on_rank: Option<u8>,
    /// With `split_on_rank`: advance to the next pile after placing a card of that rank (on any
    /// pile) instead of before placing it on a non-empty pile.
    #[serde(default, skip_serializing_if = "is_false")]
    pub split_after: bool,
    /// During this step, place any dealt card directly on the first foundation that accepts it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_foundation: bool,
    /// During this step, divert dealt cards of these ranks to the first foundation that accepts
    /// them; with `drain_foundations`, restrict draining to these ranks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub divert_ranks: Option<Vec<u8>>,
    /// After each dealt row, repeatedly move exposed top cards of the selected piles onto any
    /// accepting foundation (restricted to `divert_ranks` if set).
    #[serde(default, skip_serializing_if = "is_false")]
    pub drain_foundations: bool,
    /// The deal may run out of cards part-way through a round (the last round is short).
    #[serde(default, skip_serializing_if = "is_false")]
    pub stop_when_out: bool,
    /// With `rest`: send each card to the selected pile its rank or suit names instead of dealing
    /// round-robin (Lady of the Manor's reserves by rank, Four Colours' rows by suit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<DealRoute>,
    /// Deal `count` rounds of one card to each selected pile (face up), taking further cards
    /// off the pack and setting them aside, face down, as the rules say. The deal stops as soon
    /// as the pack runs out. The cards set aside go back on the pack's remaining cards, the
    /// last one set aside on top (the stock deals from there).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_aside: Option<SetAside>,
}

/// Cards a [`DealStep`] sets aside while dealing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SetAside {
    /// After each card dealt to a pile, every matching rule sets aside its `count`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<AsideRule>,
    /// Cards set aside after each round.
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub per_round: u16,
}

/// One set-aside rule: it fires for a dealt card of one of `ranks`, or (with
/// `rank_matches_pile`) whose rank is the position of the pile in the selection (the ace for
/// the first, the two for the second, and so on).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct AsideRule {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ranks: Vec<u8>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub rank_matches_pile: bool,
    pub count: u16,
}

impl SetAside {
    pub fn new(per_round: u16) -> SetAside {
        SetAside {
            rules: Vec::new(),
            per_round,
        }
    }

    pub fn rule(mut self, ranks: &[u8], rank_matches_pile: bool, count: u16) -> Self {
        self.rules.push(AsideRule {
            ranks: ranks.to_vec(),
            rank_matches_pile,
            count,
        });
        self
    }
}

/// How a `rest` deal step picks each card's pile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DealRoute {
    /// Pile `i` of the selection takes the cards of rank `first_rank + i` (ranks are 1 = ace).
    Rank { first_rank: u8 },
    /// Pile `i` of the selection takes the cards of the pack's `i`th suit.
    Suit,
    /// Each card of `rank` starts the next pile of group `to`; every other card goes on the
    /// selected pile with the index of the latest such start (Xerxes: the nines start the
    /// foundations and the cards after each one go on the matching row).
    Chain { rank: u8, to: String },
    /// Each card of `rank` starts the next pile of group `to`; every other card goes on the first
    /// selected pile, until `limit` of them are down (Frog: aces to the foundations, thirteen
    /// other cards to the reserve).
    Split { rank: u8, to: String },
}

impl DealStep {
    pub fn to(group: &str) -> DealStep {
        DealStep {
            to: group.to_string(),
            face_up: true,
            ..DealStep::default()
        }
    }

    pub fn each(mut self, n: u16) -> Self {
        self.count = Some(n);
        self
    }

    pub fn counts(mut self, c: &[u16]) -> Self {
        self.counts = Some(c.to_vec());
        self
    }

    pub fn rest(mut self) -> Self {
        self.rest = true;
        self
    }

    pub fn set_aside(mut self, sa: SetAside) -> Self {
        self.set_aside = Some(sa);
        self
    }

    pub fn piles(mut self, p: &[u16]) -> Self {
        self.piles = Some(p.to_vec());
        self
    }

    pub fn ranks(mut self, r: &[u8]) -> Self {
        self.ranks = Some(r.to_vec());
        self
    }

    pub fn down(mut self) -> Self {
        self.face_up = false;
        self
    }

    pub fn skip_ranks(mut self, ranks: &[u8]) -> Self {
        self.skip_ranks = ranks.to_vec();
        self
    }

    pub fn kings_to_bottom(mut self) -> Self {
        self.kings_to_bottom = true;
        self
    }

    pub fn collect(mut self, ranks: &[u8]) -> Self {
        self.collect = Some(ranks.to_vec());
        self
    }

    pub fn one_each(mut self) -> Self {
        self.one_each = true;
        self
    }

    pub fn set_base(mut self) -> Self {
        self.set_base = true;
        self
    }
}
