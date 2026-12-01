//! Stock dealing and tableau redeal rules.

use serde::{Deserialize, Serialize};

use super::cond::Cond;
use super::{is_false, is_one_u16, is_zero_u32, one};

/// How the stock deals.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct StockRules {
    /// Group the stock deals to. If it is a waste or foundation, `count` cards go onto its first
    /// pile. Otherwise (tableau, reserve, cell), `count` rounds of one card go to each pile in
    /// turn while cards remain.
    pub to: String,
    /// Cards per deal (or rounds per deal for multi-pile targets).
    #[serde(default = "one", skip_serializing_if = "is_one_u16")]
    pub count: u16,
    /// Times the waste may be turned back into the stock.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub redeals: u32,
    /// The waste may be turned back any number of times (overrides `redeals`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub unlimited_redeals: bool,
    /// Deal by itself whenever the waste is empty (and the stock isn't).
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto: bool,
    /// For a multi-pile target: deal `count` cards into the first empty pile instead of one to
    /// every pile (Accordion).
    #[serde(default, skip_serializing_if = "is_false")]
    pub first_empty: bool,
    /// For a multi-pile target: deal only to non-empty piles (or to the first pile if all are
    /// empty).
    #[serde(default, skip_serializing_if = "is_false")]
    pub skip_empty: bool,
    /// Keep the top card of the stock turned face up so it may be played or removed directly.
    #[serde(default, skip_serializing_if = "is_false")]
    pub face_up: bool,
    /// Cards per deal on each round (0-indexed by redeals used). When non-empty, overrides `count`;
    /// rounds past the end reuse the last entry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub count_per_round: Vec<u16>,
    /// For a multi-pile target: when the remaining stock has at most as many cards as this group
    /// has piles, deal one card to each pile of this group instead of `to`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_to: Option<String>,
    /// Specific piles of `to` to deal to (indices within the group). Default: all piles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub piles: Option<Vec<u16>>,
    /// For a multi-pile target: when the remaining stock has at most `final_piles.len()` cards,
    /// deal one card to each of these piles of `to` (indices within the group) instead of `piles`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_piles: Option<Vec<u16>>,
    /// For a multi-pile target with `count > 1`: deal `count` cards to each pile in turn rather
    /// than `count` rounds of one card per pile.
    #[serde(default, skip_serializing_if = "is_false")]
    pub deal_per_pile: bool,
    /// Before dealing to a multi-pile target, move the top card of each non-empty target pile `i`
    /// onto pile `i` of the named group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_to_before_deal: Option<String>,
    /// For a multi-pile target with `count > 1`: deal the first round face down and the remaining
    /// rounds face up.
    #[serde(default, skip_serializing_if = "is_false")]
    pub deal_down_then_up: bool,
    /// When gathering a multi-pile target back into the stock on redeal, gather piles in reverse
    /// order.
    #[serde(default, skip_serializing_if = "is_false")]
    pub redeal_reverse: bool,
    /// When gathering a multi-pile target back into the stock on redeal, turn the gathered
    /// stock upside down, so the first card gathered is the first one dealt again.
    #[serde(default, skip_serializing_if = "is_false")]
    pub redeal_flip_stock: bool,
    /// On redeal only gather the target group back into the stock (nothing is dealt); the stock
    /// is played from its top (Puss in the Corner).
    #[serde(default, skip_serializing_if = "is_false")]
    pub redeal_gather_only: bool,
    /// When gathering a multi-pile target back into the stock on redeal, shuffle the gathered
    /// cards before dealing them out again.
    #[serde(default, skip_serializing_if = "is_false")]
    pub redeal_shuffle: bool,
    /// On a multi-pile stock redeal, deal all gathered cards back out in rows alternating face-up
    /// and face-down (ending face-up), honoring `divert_ranks`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub redeal_deal_all_alternating: bool,
    /// For a multi-pile target: if any target piles are empty, deal only to the empty piles;
    /// otherwise deal to every target pile.
    #[serde(default, skip_serializing_if = "is_false")]
    pub deal_empty_first: bool,
    /// When dealing to a multi-pile target, divert cards of these ranks to the first accepting
    /// foundation and keep dealing until a non-diverted card lands on the current target pile.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub divert_ranks: Vec<u8>,
    /// Target pile indices within `to` for each round (0-indexed by redeals used). When non-empty,
    /// overrides `piles`; rounds past the end reuse the last entry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub piles_per_round: Vec<Vec<u16>>,
    /// When set, dealing requires at least 2 cards in the stock. If dealing leaves (or starts
    /// with) exactly 2 cards in the stock, one card is dealt face up to this group's first pile
    /// and the last card remaining in the stock is turned face up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_split_to: Option<String>,
    /// When exactly as many cards are left as the target and this group have piles together,
    /// the deal also puts one card on each pile of this group (Baroness's last seven cards).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_also_to: Option<String>,
    /// With `auto`: deal to the empty waste by itself only right after a move empties a pile of
    /// this named group, once, and let that pile (with a `refill_on_empty` refill from the waste)
    /// take the card if it stays (Q.C.: a card that fits a foundation goes there, and the row
    /// stays empty).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_for_empty: Option<String>,
    /// A deal passes over every target pile that is a whole built run from this rank (1 = ace)
    /// down to its last card, face up (Churchill: finished king piles). Nothing deals when
    /// every pile is passed over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_built_from: Option<u8>,
    /// The most times the stock may deal (a limit on draws, not on turning a waste back).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_deals: Option<u32>,
    /// A deal passes over every target pile whose top built run (face up, as far as the pile's
    /// build rule goes) includes a card of this rank (Fechter's Game: a king run on top).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_run_with_rank: Option<u8>,
    /// For a multi-pile target: deal one card at a time; if its rank equals this rank, deal it to
    /// the first empty target pile (falling back to the last non-empty pile, or the first pile if
    /// all are empty); otherwise deal it to the last non-empty target pile (or the first pile if
    /// all are empty).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_next_on_rank: Option<u8>,
    /// For a grid target group: deal either into a new row below when the grid is empty or all
    /// columns are full to the same height with a full top row, or run a two-phase hole fill
    /// within the occupied rows.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fill_grid_holes_then_row: bool,
    /// With `fill_grid_holes_then_row`: both phases repeat, and the hole fill works within the
    /// first `n` rows, where `n` is the most cards in any one column (at least 1). The deal adds a
    /// new row instead when the top row is full and every column holds the same number of cards.
    /// Phase 1 repeats passes that put a card directly above each column's first card, until none
    /// can. Phase 2 repeats passes that put a card in each column's first remaining hole, until
    /// none can or the stock runs out.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fill_grid_holes_repeat: bool,
    /// When the stock is empty and finite redeals remain, pick up `to[count - 1 - redeals_used]`
    /// face-down (top-to-bottom), deal its cards face-up rightward from that index wrapping
    /// around `to[0..count]`, and increment `redeals_used`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub redeal_redistribute_reverse: bool,
    /// When dealing one card per pile to a multi-pile target, skip pile `i` if `other_group[i]`
    /// is at its `max_cards` capacity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_when_same_index_full: Option<String>,
    /// Additional groups whose piles are swept (in reverse index order, top-to-bottom face-down)
    /// back into the stock on redeal after `to`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub redeal_from_groups: Vec<String>,
    /// With `redeal_from_groups` and a waste target: on redeal, instead of turning the waste over
    /// as the bottom of the new stock, its top card is first put on the first pile of the first
    /// swept group, and the groups are then swept (last pile first, each pile from its top) into
    /// the stock. Any further waste cards stay where they are.
    #[serde(default, skip_serializing_if = "is_false")]
    pub redeal_waste_onto_group: bool,
    /// For a multi-pile target: bracket each deal with this group's first and last piles. A deal
    /// puts one card on the first pile, then one on each pile of `to`, then one on the last pile
    /// (cards permitting), except in the final round (after every redeal has been used), which
    /// deals to `to` alone. On redeal this group's piles are gathered (each from its top, in pile
    /// order) after the target's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bookend: Option<String>,
    /// When dealing from a non-empty stock: if any pile in the named group has fewer than `n`
    /// cards, deal 1 face-up card at a time round-robin across short piles of that group until
    /// all have at least `n` cards or stock empties, instead of dealing to `to`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_up_group_to: Option<(String, u16)>,
    /// On the first redeal (`0 -> 1`), deal 1 face-up card to `to[0]` and 1 to each pile of the
    /// named group; thereafter manual deals are disabled and any emptied pile of `to[0]` or the
    /// named group automatically refills 1 face-up card from stock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redeal_switch_to_auto_refill: Option<String>,
    /// Round 1 sweeps `to` face-down onto the named single-pile discard group before dealing 1
    /// card to each pile of `to`; on redeal sweeps `to` to discard and turns discard back into
    /// stock; in round 2+ deals 1 card onto `to[0]` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sweep_to_discard_round1: Option<String>,
    /// For a waste-dealing stock: if `to[0]` is empty and stock non-empty, deals 1 to `to[0]`;
    /// otherwise sweeps `grp` in reverse pile order face-down to the bottom of stock, refills
    /// `grp` from `to[0]` then stock, and deals 1 to `to[0]` if stock remains.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sweep_group_on_waste: Option<String>,
    /// For a waste-dealing stock: after a card goes from the waste onto a pile of this group,
    /// the stock acts by itself, as if the player had dealt (or turned the waste back, if that
    /// is all it can do). Does nothing if the stock can't act.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deal_after_play_to: Option<String>,
    /// For a waste-dealing stock with redeals: an empty stock can only be redealt while the
    /// named group holds cards (and the waste holds at least as many). A redeal then moves that
    /// many of the waste's bottom-most cards back to the stock, face down, the waste's bottom
    /// card first (so the stock's top card is the one just above the bottom run), leaves the
    /// rest of the waste as it was, and deals one card as usual.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redeal_bottom_count_from: Option<String>,
    /// For a multi-pile target: if the stock has cards and some target pile is empty, deal
    /// `count` cards face up to each empty pile in turn (the stock deals only to gaps);
    /// otherwise (no gap, or the stock is out) use up one of the `redeals`: gather every target
    /// pile back into the stock, face down, shuffle it, and deal `count` cards to each pile in
    /// turn (Forest Glade).
    #[serde(default, skip_serializing_if = "is_false")]
    pub fill_empty_or_reshuffle: bool,
    /// For a multi-pile target: when counter 0 of [`super::Rules::aux`] (required) has reached this
    /// value, the next deal first uses up one of the `redeals`: every target pile is gathered
    /// back into the stock, face down, and the stock is shuffled. Then it deals as usual. Once
    /// the redeals are gone no deal is possible at that point. The aux updates are expected to
    /// count deals, and to reset the counter on that deal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reshuffle_at_counter: Option<i16>,
    /// Fan deal: `to` is a group of fan slots and this names a group of piles (one per rank,
    /// the ace's first). Counter 0 of [`super::Rules::aux`] (required, start it at -1) holds the open
    /// pile, or -1 for none. A deal first puts every fan card back on the open pile (slot by
    /// slot, each from its top). Then, with cards in the stock, it turns the stock's top card
    /// face up onto the first slot, opens the pile its rank names, and lays that pile's cards
    /// out on the other slots, bottom card on the second slot and so on up; a pile too tall for
    /// them sends its top cards to the last slot, the one before it and so on first. With the
    /// stock empty and redeals left, it instead gathers the piles of the named group face down
    /// into the stock (last pile first, each from its top) and deals them out again by the
    /// opening deal step that sets cards aside for that group, closing the open pile. Piles of
    /// the named group and the fan are not symmetric.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fan_rows: Option<String>,
    /// For a waste target: every deal moves `count` (or `count_per_round`) cards to the waste,
    /// turning the waste face down onto the stock whenever the stock runs out mid-deal and
    /// counting at most one redeal per deal. Dealing is legal while the stock holds at least that
    /// many cards or a redeal remains.
    #[serde(default, skip_serializing_if = "is_false")]
    pub wrap_mid_deal: bool,
    /// Extra redeals earned dynamically from card counts in paired piles across groups.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bonus_redeals: Option<BonusRedeals>,
    /// Condition that must hold for the stock to deal from a non-empty stock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_deal_if: Option<Cond>,
}

/// Extra redeals earned dynamically from card counts in paired piles across `groups`.
///
/// Each group in `groups` must have the same even pile count `n`. For each index `i`, the pile
/// counts across `groups` are summed, and consecutive sums `(a, b)` are paired: if
/// `a + b >= 2 * threshold`, add 2 extra redeals; else if `a >= threshold || b >= threshold`, add
/// 1. The total redeals (`stock.redeals + bonus`) is capped at `max_redeals` if set.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct BonusRedeals {
    pub groups: Vec<String>,
    pub threshold: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_redeals: Option<u32>,
}

impl BonusRedeals {
    pub fn new(groups: &[&str], threshold: u16) -> BonusRedeals {
        BonusRedeals {
            groups: groups.iter().map(|s| (*s).to_string()).collect(),
            threshold,
            max_redeals: None,
        }
    }

    pub fn max_redeals(mut self, cap: u32) -> Self {
        self.max_redeals = Some(cap);
        self
    }
}

impl StockRules {
    /// Deal one card at a time to `group`, with no redeals and no other conditions.
    pub fn to(group: &str) -> StockRules {
        StockRules {
            to: group.to_string(),
            count: 1,
            redeals: 0,
            unlimited_redeals: false,
            auto: false,
            first_empty: false,
            skip_empty: false,
            face_up: false,
            count_per_round: Vec::new(),
            final_to: None,
            piles: None,
            final_piles: None,
            deal_per_pile: false,
            drop_to_before_deal: None,
            deal_down_then_up: false,
            redeal_reverse: false,
            redeal_flip_stock: false,
            redeal_gather_only: false,
            redeal_shuffle: false,
            redeal_deal_all_alternating: false,
            deal_empty_first: false,
            divert_ranks: Vec::new(),
            piles_per_round: Vec::new(),
            final_split_to: None,
            final_also_to: None,
            auto_for_empty: None,
            skip_built_from: None,
            max_deals: None,
            skip_run_with_rank: None,
            open_next_on_rank: None,
            fill_grid_holes_then_row: false,
            fill_grid_holes_repeat: false,
            redeal_redistribute_reverse: false,
            skip_when_same_index_full: None,
            redeal_from_groups: Vec::new(),
            redeal_waste_onto_group: false,
            bookend: None,
            top_up_group_to: None,
            redeal_switch_to_auto_refill: None,
            sweep_to_discard_round1: None,
            sweep_group_on_waste: None,
            deal_after_play_to: None,
            redeal_bottom_count_from: None,
            fill_empty_or_reshuffle: false,
            reshuffle_at_counter: None,
            fan_rows: None,
            wrap_mid_deal: false,
            bonus_redeals: None,
            can_deal_if: None,
        }
    }

    pub fn wrap_mid_deal(mut self) -> Self {
        self.wrap_mid_deal = true;
        self
    }

    pub fn bonus_redeals(mut self, bonus: BonusRedeals) -> Self {
        self.bonus_redeals = Some(bonus);
        self
    }

    pub fn reshuffle_at_counter(mut self, value: i16) -> Self {
        self.reshuffle_at_counter = Some(value);
        self
    }

    pub fn fill_empty_or_reshuffle(mut self) -> Self {
        self.fill_empty_or_reshuffle = true;
        self
    }

    pub fn fan_rows(mut self, group: &str) -> Self {
        self.fan_rows = Some(group.to_string());
        self
    }

    pub fn redeal_bottom_count_from(mut self, group: &str) -> Self {
        self.redeal_bottom_count_from = Some(group.to_string());
        self
    }

    pub fn deal_after_play_to(mut self, group: &str) -> Self {
        self.deal_after_play_to = Some(group.to_string());
        self
    }

    pub fn open_next_on_rank(mut self, rank: u8) -> Self {
        self.open_next_on_rank = Some(rank);
        self
    }

    pub fn redeal_redistribute_reverse(mut self) -> Self {
        self.redeal_redistribute_reverse = true;
        self
    }

    pub fn skip_when_same_index_full(mut self, group: &str) -> Self {
        self.skip_when_same_index_full = Some(group.to_string());
        self
    }

    pub fn redeal_from_groups(mut self, groups: &[&str]) -> Self {
        self.redeal_from_groups = groups.iter().map(|s| s.to_string()).collect();
        self
    }

    pub fn bookend(mut self, group: &str) -> Self {
        self.bookend = Some(group.to_string());
        self
    }

    pub fn redeal_waste_onto_group(mut self) -> Self {
        self.redeal_waste_onto_group = true;
        self
    }

    pub fn top_up_group_to(mut self, group: &str, len: u16) -> Self {
        self.top_up_group_to = Some((group.to_string(), len));
        self
    }

    pub fn redeal_switch_to_auto_refill(mut self, group: &str) -> Self {
        self.redeal_switch_to_auto_refill = Some(group.to_string());
        self
    }

    pub fn sweep_to_discard_round1(mut self, discard: &str) -> Self {
        self.sweep_to_discard_round1 = Some(discard.to_string());
        self
    }

    pub fn sweep_group_on_waste(mut self, group: &str) -> Self {
        self.sweep_group_on_waste = Some(group.to_string());
        self
    }

    pub fn can_deal_if(mut self, cond: Cond) -> Self {
        self.can_deal_if = Some(cond);
        self
    }
}

/// Gathering a group's cards and dealing them out again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct RedealRules {
    /// The group gathered and redealt.
    pub group: String,
    /// How many redeals are allowed.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub times: u32,
    /// Any number of redeals (overrides `times`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub unlimited: bool,
    pub how: RedealHow,
}

impl RedealRules {
    /// One redeal of `group`, dealt `how`. Set `times` or `unlimited` for more.
    pub fn new(group: &str, how: RedealHow) -> RedealRules {
        RedealRules {
            group: group.to_string(),
            times: 1,
            unlimited: false,
            how,
        }
    }
}

/// How a redeal deals the gathered cards.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RedealHow {
    /// Keep the cards in order and deal them back `per_pile` at a time to each pile in turn,
    /// starting from the first pile's top cards (Cruel). Fewer piles may end up in use. If there
    /// are more cards than `per_pile` for every pile, the surplus is shared out: each pile gets
    /// an equal part and the first few one more.
    Regroup { per_pile: u16 },
    /// Shuffle the gathered cards, then deal `per_pile` to each pile in turn (La Belle Lucie),
    /// sharing out any surplus as for [`RedealHow::Regroup`].
    Shuffle { per_pile: u16 },
    /// Grid games: leave each row's built sequence in place, shuffle every other card, and
    /// deal them back leaving one gap straight after each sequence (Montana).
    GridShuffle,
    /// Close the gaps: slide the cards forward in reading order, then fill the empty places
    /// at the end from `refill_from`'s top card, turned face up (Monte Carlo).
    Compact {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refill_from: Option<String>,
    },
    /// Grid games: leave each row's built sequence in place, shuffle every other card, and
    /// deal them back leaving the gaps at random positions among the non-sequence slots.
    GridShuffleRandomGaps,
    /// Move each pile's bottom card to its top (Crescent).
    RotateBottom,
    /// Gather piles left-to-right (reversing each pile) and deal all cards back row-by-row.
    DealRows,
    /// On redeal `k` (0-indexed), pick up pile `k` and deal its cards one-by-one across the group
    /// starting at pile `k` and wrapping around.
    RedistributePile,
    /// Gather all cards of the group, shuffle them, and replay the group's opening deal steps.
    ShuffleRedeal,
    /// As `shuffle`, but every card is dealt face down except the top card of a pile that gets at
    /// least two (Fascination Fan: the dealing goes round in three passes, the last face up).
    ShuffleTopUp { per_pile: u16 },
    /// Grid games: leave each row's built sequence in place, shuffle every other card, and deal
    /// them back leaving one gap at the last column of each row.
    GridShuffleEndGaps,
    /// Gather as `deal_rows`, then deal row by row where each row starts one pile further right
    /// than the last: the first row to every pile, the next to all but the first, and so on
    /// (Usk).
    DealStaircase,
    /// Grid games: slide cards in each column upward to the topmost empty cells (preserving
    /// relative order), then fill remaining empty cells in row-major order (one face-up card each)
    /// from `refill_from`.
    CompactColumns {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refill_from: Option<String>,
    },
    /// Fill empty cells in row-major order (one face-up card each) from `refill_from` without
    /// shifting existing cards.
    FillEmpty { refill_from: String },
    /// Gather the group's piles and the `reserve` group into one stack, face down, and shuffle
    /// it. Then deal face up to each pile in turn until it holds `per_pile` cards, setting aside
    /// on a foundation (when one takes it) every card of the `divert_ranks` that comes up. What
    /// is left goes back to the reserve, face down (Intelligence).
    ShuffleFill {
        per_pile: u16,
        reserve: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        divert_ranks: Vec<u8>,
    },
}
