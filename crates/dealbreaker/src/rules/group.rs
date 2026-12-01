//! Group-level pile rules, build rules, empty rules, movement units, and layouts.

use serde::{Deserialize, Serialize};

use super::cond::Cond;
use super::{is_false, is_one_u16, is_one_u8, is_zero_u8, one, one_or_many, one_u8};
use crate::card::{Color, Suit};

/// What a group of piles is for. The kind sets defaults and tells the solver how to treat it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PileKind {
    /// Main playing piles.
    Tableau,
    /// Where cards are built to win (or discarded to, in removal games).
    Foundation,
    /// Free cells: hold one card each by default.
    Cell,
    /// Cards that may be played from but not onto.
    Reserve,
    /// The face-down stock. At most one pile.
    Stock,
    /// Where the stock deals to. At most one pile.
    Waste,
}

/// One group of identical piles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct GroupRules {
    /// Name used in deal steps, solutions and states, e.g. "tableau".
    pub name: String,
    pub kind: PileKind,
    #[serde(default = "one", skip_serializing_if = "is_one_u16")]
    pub count: u16,
    /// What may be placed on a pile's top card. Default: foundations build up in suit; every
    /// other kind accepts nothing on a non-empty pile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<Build>,
    /// What an empty pile accepts. Default: foundations take the pack's first rank; tableaux and
    /// cells take any card; reserves, stock and waste take none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty: Option<EmptyRule>,
    /// Which cards may leave a pile. Default: one card for tableaux, cells, reserves and the
    /// waste; none for foundations and the stock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moves: Option<MoveUnit>,
    /// Most cards the pile may hold. Default: 1 for cells, unlimited otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cards: Option<u16>,
    /// Fewest cards that must remain on the pile (cards at or below this depth cannot leave).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_cards: Option<u16>,
    /// Most cards the pile accepts in one move. Default: 1 for foundations (a whole suit for
    /// `complete_runs`), unlimited otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_accept: Option<u16>,
    /// Only cards coming from these groups are accepted (default: any group).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepts_from: Option<Vec<String>>,
    /// Only cards coming from these groups are accepted onto an empty pile (default: same as
    /// `accepts_from`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty_accepts_from: Option<Vec<String>>,
    /// When a pile in this group empties, refill it automatically with the top card of the
    /// first non-empty pile of these groups, tried in order (Canfield's tableau from its
    /// reserve; many games from the waste, then the stock). Stock cards are turned face up.
    /// Groups to try in order; a group name or a list.
    #[serde(
        default,
        deserialize_with = "one_or_many",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub refill_from: Vec<String>,
    /// Cards moved per automatic refill from `refill_from` (default 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refill_count: Option<u16>,
    /// For piles that overlap (Pyramid, TriPeaks): which piles cover which.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
    /// Foundation only accepts a whole suit sequence at once, moved together (Spider).
    #[serde(default, skip_serializing_if = "is_false")]
    pub complete_runs: bool,
    /// A pile accepts cards only from piles of its own group exactly this many places after
    /// it (Accordion: 1 and 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach: Option<Vec<u16>>,
    /// With `reach`: also accept from piles this many places before the destination pile.
    #[serde(default, skip_serializing_if = "is_false")]
    pub reach_both_ways: bool,
    /// With `reach` on a grid layout: a distance of one place only counts within a row (so a pile
    /// does not reach round the end of a row). With distances of one and the row length the
    /// piles reached are the four neighbours (Rectangular Rovers).
    #[serde(default, skip_serializing_if = "is_false")]
    pub reach_grid: bool,
    /// Cards from piles of this same group are taken only as the whole pile (Dutchess).
    #[serde(default, skip_serializing_if = "is_false")]
    pub accept_whole_from_group: bool,
    /// A run of several cards put on a pile of this group must also be a valid run under that
    /// pile's own build rule (a descending run cannot go on a pile that builds up).
    #[serde(default, skip_serializing_if = "is_false")]
    pub run_must_fit_build: bool,
    /// With `moves: run`: cards leave a pile as a run only if each adjacent pair fits at least one
    /// of these builds, instead of the pile's own build (which then governs only what the pile
    /// accepts). Without jokers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub move_runs_by: Vec<Build>,
    /// A pile takes this many cards of one rank in a row, then goes on to the next rank of the
    /// pack, wrapping round (Four by Four). Use with `build: any/any` so nothing is ruled out
    /// before the pile itself is looked at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_rank: Option<u16>,
    /// With a `covers` layout: a pile covered by one pile only may take that whole pile at once
    /// even while it is covered, if the cards build on it (Interlock's drop-down move).
    #[serde(default, skip_serializing_if = "is_false")]
    pub dropdown: bool,
    /// See [`FromPileMap`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_pile_map: Option<FromPileMap>,
    /// See [`ClearTops`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear_tops: Option<ClearTops>,
    /// While no redeal has happened yet, these bans apply.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub first_round_bans: Vec<FirstRoundBan>,
    /// For a win by rows on a group whose `empty` rule is not `after_left`: the rank each row
    /// starts with (Rectangular Rovers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_start: Option<u8>,
    /// When a card is placed on a non-empty pile of this group, first move the destination pile's
    /// existing cards to this group's first pile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replace_on_drop: Option<String>,
    /// Keep the group packed: whenever a pile empties, the piles after it slide forward.
    #[serde(default, skip_serializing_if = "is_false")]
    pub compact: bool,
    /// Piles accept only cards of this suit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suit: Option<Suit>,
    /// Piles accept no card of this suit, and nothing may be built on one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude_suit: Option<Suit>,
    /// Empty piles accept only cards of this suit (non-empty piles follow `build` as usual).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty_suit: Option<Suit>,
    /// Piles accept only cards of this colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    /// Different rules for particular piles of the group (Calculation's foundations, each
    /// building by a different step from a different base).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub piles: Vec<PileOverride>,
    /// Jokers are wild on these piles: a joker stands for any card that would be legal where
    /// it lies. It may be placed wherever some card could be (by the build rule, or the empty
    /// rule on an empty pile), and a card may be built on it if it could be built on some card
    /// the joker could stand for, given the cards beneath it. The joker's stand-in is never
    /// fixed: it is whatever keeps the pile legal. Where jokers aren't wild, a joker can only
    /// go to an empty pile that takes any card, and nothing is built on it. Default: wild
    /// everywhere but foundations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wild: Option<bool>,
    /// Each pile after the first only accepts a card whose rank is already present on the
    /// previous pile in the group (when empty, it must match the previous pile's bottom card).
    #[serde(default, skip_serializing_if = "is_false")]
    pub requires_rank_on_prev: bool,
    /// A pile with fewer cards than the longest pile in this group only accepts a card whose rank
    /// matches the card at the same index in the longest pile.
    #[serde(default, skip_serializing_if = "is_false")]
    pub match_longest_rank: bool,
    /// Most cards that may be placed onto an empty pile in one move. Default: same as `max_accept`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty_max_accept: Option<u16>,
    /// When a pile in this group becomes empty, shift the movable face-up run from the next pile
    /// into it, leaving any face-down cards behind.
    #[serde(default, skip_serializing_if = "is_false")]
    pub compact_face_up: bool,
    /// When refilling from a multi-pile group in `refill_from`, take from the pile with the most
    /// cards (ties broken by lowest index) rather than the first non-empty pile.
    #[serde(default, skip_serializing_if = "is_false")]
    pub refill_largest: bool,
    /// Refill a pile in this group only when a move just emptied it, rather than also filling
    /// pre-existing empty piles when a refill source later receives a card.
    #[serde(default, skip_serializing_if = "is_false")]
    pub refill_on_empty: bool,
    /// Most consecutive face-up cards of the same rank allowed at the top of a pile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_same_rank: Option<u8>,
    /// Cards may leave only the first or last non-empty pile of this group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub move_from_frontier: Option<Frontier>,
    /// With an `empty` rule of one rank: once this many piles of the group start with a card of
    /// that rank, empty piles accept any card (Scorpion Towers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty_open_after_bases: Option<u16>,
    /// Empty piles take any card once the first pile of the named group is full (The Plot: once
    /// the first foundation holds a whole suit the empty rows are open).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty_open_when_full: Option<String>,
    /// Only automatically turn a pile's face-down top card face up when it is the sole card left
    /// in the pile.
    #[serde(default, skip_serializing_if = "is_false")]
    pub flip_only_last: bool,
    /// When a pile is one card shy of `max_cards`, its final card must come from the pile at the
    /// same index within this group (overriding `accepts_from`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_from_same_index: Option<String>,
    /// When `build.dir` is `either`, the first two-card pile in this group locks the build
    /// direction (up or down) for every pile in the group.
    #[serde(default, skip_serializing_if = "is_false")]
    pub lock_build_dir: bool,
    /// Never automatically turn face-down cards in this group face up (cards may still be drawn
    /// face up by `refill_from`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub no_flip: bool,
    /// When refilling an emptied pile from `refill_from`, take from the pile at the same index
    /// within the source group rather than the first non-empty pile.
    #[serde(default, skip_serializing_if = "is_false")]
    pub refill_same_index: bool,
    /// When refilling an emptied pile from `refill_from`, take from the pile at index `i % m`
    /// within the source group (where `m` is the source group's size), falling back to the nearest
    /// non-empty pile (`+1`, `-1`, `+2`, `-2`, ...).
    #[serde(default, skip_serializing_if = "is_false")]
    pub refill_nearest: bool,
    /// Only allow building onto a non-empty pile if its bottom card satisfies the pile's `empty`
    /// rule.
    #[serde(default, skip_serializing_if = "is_false")]
    pub require_valid_base: bool,
    /// When set, moving from one pile of this group onto another may swap the two piles instead
    /// of building.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swap_bases: Option<SwapBases>,
    /// A card on a pile of this group may move only while it is the same card (suit and rank) as
    /// the face-up top card of the waste, and then it swaps places with another single-card pile
    /// of the group under this adjacency (a grid group). After a swap the stock acts as if the
    /// player had dealt, or turned the waste back if that is all it can do; if it can do nothing,
    /// the waste's top card is turned face down and no card can move again. Needs a
    /// waste-dealing stock; give the group `moves: none` and `accepts_from: []` so the ordinary
    /// rules offer nothing. The piles are not interchangeable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swap_on_waste_match: Option<Adjacency>,
    /// With `moves: supermove`, also allow moving a complete suit-length built run regardless of
    /// empty cells and columns.
    #[serde(default, skip_serializing_if = "is_false")]
    pub supermove_complete_run: bool,
    /// Cards coming from these groups are accepted onto empty or non-empty piles without checking
    /// `build` or `empty` rules (capacity limits still apply).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unrestricted_from: Option<Vec<String>>,
    /// When `build.dir` is `either`, each pile locks its own build direction (up or down) once it
    /// holds two cards.
    #[serde(default, skip_serializing_if = "is_false")]
    pub lock_pile_dir: bool,
    /// A pile holding `max_cards` cards that all follow its build rule is closed: no card may be moved from it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub freeze_when_built: bool,
    /// A pile whose top card is face down takes any cards at all (Blind Patience).
    #[serde(default, skip_serializing_if = "is_false")]
    pub accept_on_face_down: bool,
    /// Piles of this group from this index on take nothing from the piles of this group before it
    /// (Club: the three top rows never give to the lower eight).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub one_way_split: Option<u16>,
    /// A face-down top card may be moved: it turns face up as it goes (Blind Patience, where the
    /// player turns a card over by hand and then plays it).
    #[serde(default, skip_serializing_if = "is_false")]
    pub move_face_down_top: bool,
    /// Fixed sequence of ranks required at each pile depth (index 0 for the bottom card, index 1
    /// for the second, etc.). Replaces the rank check of `empty` and `build.dir`; `build.by`,
    /// `suit`, `empty_suit`, `color`, and `max_cards` still apply.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rank_sequence: Vec<u8>,
    /// Maximum cards accepted in a single move onto a non-empty pile of this group.
    /// Defaults to `max_accept`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub non_empty_max_accept: Option<u16>,
    /// No two non-empty piles in this group may share the same suit on their bottom card.
    #[serde(default, skip_serializing_if = "is_false")]
    pub unique_suits: bool,
    /// No two non-empty piles in this group may share the same rank on their bottom card
    /// (Elevens' reserves).
    #[serde(default, skip_serializing_if = "is_false")]
    pub unique_ranks: bool,
    /// The bottom cards of this group's piles must always have different ranks forming one run
    /// of consecutive ranks that may wrap round the pack (Triple Alliance's reserves).
    #[serde(default, skip_serializing_if = "is_false")]
    pub cyclic_ranks: bool,
    /// Every non-empty pile in this group must have the same suit on its bottom card as the
    /// others (Suit Elevens' reserves).
    #[serde(default, skip_serializing_if = "is_false")]
    pub same_suit_group: bool,
    /// Every non-empty pile in this group must have the same rank on its bottom card as the
    /// others (Tens' reserves).
    #[serde(default, skip_serializing_if = "is_false")]
    pub same_rank_group: bool,
    /// As soon as every pile of this group holds a card, move all their cards to the first pile
    /// of the named group (Elevens' reserves going to the discard).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear_when_full: Option<String>,
    /// With `clear_when_full`: clear only when every pile's bottom card has the same rank
    /// (Foursome's four reserves).
    #[serde(default, skip_serializing_if = "is_false")]
    pub clear_same_rank: bool,
    /// Whenever the top card of a pile of this group is face up and of this rank (1 = ace), play
    /// it to the first foundation that takes it, whatever that foundation's other conditions
    /// (Strategy +: aces leave the talon by themselves). Rank 0 means any rank (Q.C.: every waste
    /// card that fits a foundation goes there).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_foundation_rank: Option<u8>,
    /// When a move leaves a pile of this group holding exactly one card fewer than the group has
    /// piles, all of them face down, those cards are turned up one by one and each goes onto a
    /// different one of the other piles (in order). The pile is then dealt one face-down card
    /// per other pile from the stock, then one more face up, as far as the stock lasts.
    #[serde(default, skip_serializing_if = "is_false")]
    pub spill_when_hollow: bool,
    /// With `complete_runs`: how many cards make a complete run (default: the number of ranks).
    /// Simplex: four of a kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_len: Option<u8>,
    /// While the stock is non-empty, forbid building onto a single-card pile in this group and
    /// forbid moving a card from a single-card pile in this group onto another non-empty pile of
    /// this group.
    #[serde(default, skip_serializing_if = "is_false")]
    pub no_build_single_while_stock: bool,
    /// When refilling an emptied pile from the stock with `refill_count > 1`, deal the first card
    /// face down unless it is the last card in the stock, and the remaining cards face up.
    #[serde(default, skip_serializing_if = "is_false")]
    pub refill_first_face_down: bool,
    /// The top card of pile `i` in this group is kept face down while pile `i` of the named group
    /// is non-empty, and face up otherwise (overrides `no_flip`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face_down_while_same_index_non_empty: Option<String>,
    /// When the destination pile holds a single card, accept any single card regardless of `build`
    /// rules.
    #[serde(default, skip_serializing_if = "is_false")]
    pub accept_any_on_single: bool,
    /// Empty pile `i` of this group accepts cards only while pile `i % other.len()` of the
    /// named group is non-empty and the incoming card's suit matches that pile's bottom card's
    /// suit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty_match_suit_of: Option<String>,
    /// Moving a single card onto a non-empty pile `to` of this group pushes `to`'s top card to the
    /// first accepting pile among these groups (tried in order) before placing the moved card.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub push_off_to: Vec<String>,
    /// With `push_off_to`: the pushed-off card is placed on its destination pile by the push-off
    /// itself, so the destination's own acceptance limits do not apply to it. The destination is
    /// still checked for its build rule, empty rule, capacity (`max_cards`) and availability, but
    /// not for `accepts_from`/`empty_accepts_from` membership or `max_accept`/`empty_max_accept`/
    /// `non_empty_max_accept`. This lets a destination refuse direct moves from this group while
    /// still receiving pushed-off cards.
    #[serde(default, skip_serializing_if = "is_false")]
    pub push_off_bypasses_accept: bool,
    /// When a move empties pile `i` in this grid group, count contiguous non-empty piles directly
    /// above `i` (`k` piles) and shift the bottom `k / 2` of them down by one row.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fission_shift: bool,
    /// Permissive jokers: a joker may be placed onto any non-empty face-up pile in this group
    /// (even if the top card is in `blocked_ranks`), and any card or movable run may be placed
    /// onto a pile whose top card is a joker (ignoring build rank/suit/color constraints).
    #[serde(default, skip_serializing_if = "is_false")]
    pub wild_permissive: bool,
    /// A joker (or a unit starting with one) may be placed on any pile of this group, empty or
    /// not, whatever the build and empty rules say. Capacity limits still apply, and nothing
    /// else is let onto a joker by this.
    #[serde(default, skip_serializing_if = "is_false")]
    pub joker_anywhere: bool,
    /// This group takes jokers only; no real card is ever admitted.
    #[serde(default, skip_serializing_if = "is_false")]
    pub joker_only: bool,
    /// This group rejects jokers (even on empty piles).
    #[serde(default, skip_serializing_if = "is_false")]
    pub no_jokers: bool,
    /// Moving a joker off the top of a pile of this group sends every card left in that pile,
    /// face down, back to the stock, which is then reshuffled (deterministically from the
    /// game's seed). Needs a stock.
    #[serde(default, skip_serializing_if = "is_false")]
    pub joker_bomb: bool,
    /// Cards are added only while the pile's total stays within a target (Ladybug's rows).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sum_limit: Option<SumLimit>,
    /// When a pile is refilled from another group, a card of these ranks that a foundation
    /// takes goes there instead, and the next card is taken (Intelligence's aces).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refill_divert_ranks: Vec<u8>,
    /// Fewest cards accepted in a single move onto a pile of this group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_accept: Option<u16>,
    /// See [`FromPileSets`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_pile_sets: Option<FromPileSets>,
    /// See [`FlushAtLen`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flush_at_len: Option<FlushAtLen>,
    /// When placing a card onto pile `dst` at depth `k = dst.len()`, require its suit to match
    /// `other[k]` for every pile `other` in this group with `other.len() > k`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub match_depth_suit: bool,
    /// For a single-pile source group: deals one card face up onto `to[0]` via a dedicated action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_stock: Option<SecondaryStock>,
    /// When a move takes the last card from a pile of this group, every empty pile of another
    /// group is refilled from the stock. See [`LeaveRefill`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refill_group_on_leave: Option<LeaveRefill>,
    /// Whenever cards leave a pile of this group, the pile is topped up at once with the stock's
    /// top card, face up (if the stock has any), even when cards are left in it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub refill_self_on_leave: bool,
    /// A holding pile whose cards are cleared as a set once their total comes right (the
    /// reserve in games that discard card combinations). See [`Staging`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staging: Option<Staging>,
    /// When a pile of this group holds exactly two cards whose bottom card has one of the listed
    /// ranks, both go at once to the pile of another group that belongs to the bottom card's
    /// suit. See [`PairFlush`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pair_flush: Vec<PairFlush>,
    /// Piles built in tiers on their first face-up card, one card at a time, and cleared once
    /// four cards are face up. See [`TieredSet`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tiered_set: Option<TieredSet>,
    /// Empty piles open sequentially in suit-mirrored columns with lowest-rank and
    /// no-existing-build guards. See [`StagedEmpty`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staged_empty: Option<StagedEmpty>,
    /// In a grid of single-card piles, an empty cell accepts a card only if at least one of its
    /// eight neighbours is occupied, no two cards of rank `>= separator_from` are orthogonally
    /// adjacent, and every completed orthogonal run of cards with rank `< separator_from`
    /// (bounded by separators or grid edges, with no empty cells inside) has an even rank sum.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub even_segments: Option<u8>,
    /// Condition that must hold for a pile in this group to accept a move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_accept_if: Option<Cond>,
    /// Condition that must hold for an empty pile in this group to accept a move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_empty_accept_if: Option<Cond>,
    /// Condition that must hold for cards to leave a pile in this group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_leave_if: Option<Cond>,
    /// Condition that must hold for an exposed face-down top card in this group to flip face up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flip_if: Option<Cond>,
    /// Condition that must hold for emptied piles in this group to automatically refill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refill_if: Option<Cond>,
    /// Condition that must hold for `compact` to close gaps in this group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_if: Option<Cond>,
}

/// Part of [`GroupRules::staged_empty`]. Empty piles of the group open strictly in index order
/// (`i - 1` must be non-empty). The first `stride` piles must each take a distinct suit, and
/// every pile `i >= stride` must match the suit of pile `i - stride`. In addition, a card may
/// start an empty pile only when:
///
/// - no pile in `source` has a face-up top card of the same suit with a strictly lower rank, and
/// - no non-empty pile in this group can currently accept the card under its build rule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct StagedEmpty {
    pub stride: u16,
    pub source: String,
}

impl StagedEmpty {
    pub fn new(stride: u16, source: &str) -> StagedEmpty {
        StagedEmpty {
            stride,
            source: source.to_string(),
        }
    }
}

/// Part of [`GroupRules::tiered_set`]. A card is worth its rank (ace 1 to king 13), a joker
/// `joker_value`. The first face-up card of a pile is its base, and what a card needs depends on
/// how many cards are face up on the pile:
///
/// - one: its value plus `bonus` must reach the base's value;
/// - two: its value plus the value of the second card must reach the base's value;
/// - three: it must be of the base's suit, or a joker.
///
/// Nothing goes onto an empty pile. As soon as four cards are face up, those four move to `to`
/// and the card below them (if any) is turned up by the usual flipping. The group needs a build
/// rule other than `none` (`any` is the natural choice); the tiers replace its other tests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct TieredSet {
    pub to: String,
    pub bonus: u16,
    pub joker_value: u16,
}

impl TieredSet {
    pub fn new(to: &str, bonus: u16, joker_value: u16) -> TieredSet {
        TieredSet {
            to: to.to_string(),
            bonus,
            joker_value,
        }
    }
}

/// Secondary stock rule for a single-pile source group that deals one card face up onto `to[0]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SecondaryStock {
    /// Target group whose first pile receives dealt cards.
    pub to: String,
    /// Only allow dealing while `to[0]` is empty (unless `stay_unlocked_below` applies).
    #[serde(default, skip_serializing_if = "is_false")]
    pub unlock_when_to_empty: bool,
    /// With `unlock_when_to_empty`: once this source pile holds fewer than `n` cards, allow
    /// dealing even when `to[0]` is non-empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stay_unlocked_below: Option<u16>,
}

impl SecondaryStock {
    /// Deal one card at a time face up onto `group`'s first pile.
    pub fn to(group: &str) -> SecondaryStock {
        SecondaryStock {
            to: group.to_string(),
            unlock_when_to_empty: false,
            stay_unlocked_below: None,
        }
    }

    pub fn unlock_when_to_empty(mut self) -> Self {
        self.unlock_when_to_empty = true;
        self
    }

    pub fn stay_unlocked_below(mut self, n: u16) -> Self {
        self.stay_unlocked_below = Some(n);
        self
    }
}

/// When two piles in the same group may swap their contents on a move from one to the other.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SwapBases {
    /// Swap two single-card piles when each card satisfies the other pile's `empty` rule.
    BothSingle,
    /// Swap two non-empty piles with different `empty` rules when their bottom cards differ in
    /// rank and at least one bottom card satisfies the other pile's `empty` rule.
    EitherPile,
    /// Swap two single-card piles of groups that both use this mode when the piles take
    /// different kinds of card, each card is one the other pile takes, and the second card is
    /// not one its own pile would take from the first's side (Hemispheres: a red card in the
    /// black half swaps with a black card in the red half).
    Crossing,
}

/// Which pile of a group is the only one whose cards may move.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Frontier {
    /// The last non-empty pile of the group.
    Last,
    /// The first non-empty pile of the group.
    First,
}

/// When every pile of the group holds a card and the top cards' ranks (ace 1 ... king 13) add
/// up to `sum`, each top card goes to the `to` group (Ninety-One).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ClearTops {
    pub to: String,
    pub sum: u16,
}

impl ClearTops {
    pub fn new(to: &str, sum: u16) -> ClearTops {
        ClearTops {
            to: to.to_string(),
            sum,
        }
    }
}

/// Which pile of this group a pile of `group` may send cards to (Rittenhouse's foundations).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct FromPileMap {
    /// Group the cards come from.
    pub group: String,
    /// For each pile of that group, the only pile of this group it may send cards to, or -1 for
    /// any.
    pub to: Vec<i16>,
    /// Apply this restriction only while the stock pile is non-empty.
    #[serde(default, skip_serializing_if = "is_false")]
    pub only_when_stock_non_empty: bool,
    /// Apply this restriction only when the destination pile is non-empty.
    #[serde(default, skip_serializing_if = "is_false")]
    pub only_non_empty_dest: bool,
    /// Cards whose rank is in this list bypass the pile restriction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub except_ranks: Vec<u8>,
}

impl FromPileMap {
    pub fn new(group: &str, to: &[i16]) -> FromPileMap {
        FromPileMap {
            group: group.to_string(),
            to: to.to_vec(),
            only_when_stock_non_empty: false,
            only_non_empty_dest: false,
            except_ranks: Vec::new(),
        }
    }

    pub fn only_when_stock_non_empty(mut self) -> Self {
        self.only_when_stock_non_empty = true;
        self
    }

    pub fn only_non_empty_dest(mut self) -> Self {
        self.only_non_empty_dest = true;
        self
    }

    pub fn except_ranks(mut self, ranks: &[u8]) -> Self {
        self.except_ranks = ranks.to_vec();
        self
    }
}

/// A limit on the total of a pile.
///
/// A card adds its `values` entry (ranks 1 to 13) to the pile's total. Cards of a `lift_rank`
/// add nothing, but while the pile holds one, a total below `target` counts as `target`. A
/// card may be added only if the total then stays at most `target`, and a pile that reaches
/// `max_cards` must total exactly `target`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SumLimit {
    pub target: u16,
    /// What each rank adds, from ace to king (13 entries).
    pub values: Vec<u16>,
    /// Ranks that lift a low total to the target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lift_ranks: Vec<u8>,
}

impl SumLimit {
    pub fn new(target: u16, values: &[u16]) -> SumLimit {
        SumLimit {
            target,
            values: values.to_vec(),
            lift_ranks: Vec::new(),
        }
    }

    pub fn lift_ranks(mut self, ranks: &[u8]) -> Self {
        self.lift_ranks = ranks.to_vec();
        self
    }
}

/// Which piles of this group each pile of `group` may send cards to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct FromPileSets {
    /// Group the cards come from.
    pub group: String,
    /// For each pile of that group, the pile indices of this group it may send cards to.
    pub to: Vec<Vec<u16>>,
}

impl FromPileSets {
    pub fn new(group: &str, to: Vec<Vec<u16>>) -> FromPileSets {
        FromPileSets {
            group: group.to_string(),
            to,
        }
    }
}

/// When a pile reaches `len` cards, optionally pull one card from `pull_from` onto it, then flush
/// all cards of the pile (bottom-to-top) onto `to[0]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct FlushAtLen {
    pub len: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_from: Option<String>,
    pub to: String,
}

impl FlushAtLen {
    pub fn new(len: u16, to: &str) -> FlushAtLen {
        FlushAtLen {
            len,
            pull_from: None,
            to: to.to_string(),
        }
    }

    pub fn pull_from(mut self, group: &str) -> Self {
        self.pull_from = Some(group.to_string());
        self
    }
}

/// Part of [`GroupRules::refill_group_on_leave`]: one face-up card from the stock goes onto each
/// empty pile of `group`, in order. If the stock runs out first and `reshuffle_from` still holds
/// cards, they are turned over, shuffled into the stock, and the refilling goes on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct LeaveRefill {
    /// Group whose empty piles are refilled.
    pub group: String,
    /// Group (its first pile) shuffled back into an exhausted stock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reshuffle_from: Option<String>,
}

impl LeaveRefill {
    pub fn new(group: &str) -> LeaveRefill {
        LeaveRefill {
            group: group.to_string(),
            reshuffle_from: None,
        }
    }

    pub fn reshuffle_from(mut self, group: &str) -> Self {
        self.reshuffle_from = Some(group.to_string());
        self
    }
}

/// Part of [`GroupRules::staging`]. Cards below `court_from` (rank 1 = ace) are pips and count
/// for their rank; the rest are courts and count for nothing. A pile is cleared, all at once, into
/// the first pile of group `to` when it holds exactly the `court_set` ranks (if given), or when its
/// pips sum to `pip_sum` with `pip_courts` courts among its cards. The pile takes any card,
/// subject to the optional limits below.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Staging {
    /// Group receiving a cleared pile.
    pub to: String,
    /// Lowest rank that is a court.
    pub court_from: u8,
    /// Pip total that clears the pile.
    pub pip_sum: u16,
    /// Courts the pile must hold alongside a clearing pip total.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub pip_courts: u8,
    /// A pile holding exactly these ranks (one card each) clears whatever the pips.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub court_set: Vec<u8>,
    /// No two cards of one rank may sit on the pile.
    #[serde(default, skip_serializing_if = "is_false")]
    pub distinct_ranks: bool,
    /// At most this many courts may sit on the pile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_courts: Option<u8>,
    /// A pip may be added only if the pip total stays within `pip_sum`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub cap_pip_sum: bool,
    /// The pip that would be the `n`th on the pile must bring the pip total to exactly `pip_sum`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exact_at_pips: Option<u8>,
}

impl Staging {
    pub fn new(to: &str, court_from: u8, pip_sum: u16) -> Staging {
        Staging {
            to: to.to_string(),
            court_from,
            pip_sum,
            pip_courts: 0,
            court_set: Vec::new(),
            distinct_ranks: false,
            max_courts: None,
            cap_pip_sum: false,
            exact_at_pips: None,
        }
    }

    pub fn pip_courts(mut self, n: u8) -> Self {
        self.pip_courts = n;
        self
    }

    pub fn court_set(mut self, ranks: &[u8]) -> Self {
        self.court_set = ranks.to_vec();
        self
    }

    pub fn distinct_ranks(mut self) -> Self {
        self.distinct_ranks = true;
        self
    }

    pub fn max_courts(mut self, n: u8) -> Self {
        self.max_courts = Some(n);
        self
    }

    pub fn cap_pip_sum(mut self) -> Self {
        self.cap_pip_sum = true;
        self
    }

    pub fn exact_at_pips(mut self, n: u8) -> Self {
        self.exact_at_pips = Some(n);
        self
    }
}

/// Part of [`GroupRules::pair_flush`]: a two-card pile whose bottom card has a rank in
/// `bottom_ranks` is cleared into the pile of group `to` that belongs to the bottom card's suit
/// (`to` has one pile per suit of the pack, in the pack's suit order).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct PairFlush {
    /// Ranks of the bottom card that trigger this flush.
    pub bottom_ranks: Vec<u8>,
    /// Group receiving the pair.
    pub to: String,
    /// If set, the card of this rank ends up underneath the other whichever way round the pair
    /// lay; otherwise the pair keeps its order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<u8>,
}

impl PairFlush {
    pub fn new(bottom_ranks: &[u8], to: &str) -> PairFlush {
        PairFlush {
            bottom_ranks: bottom_ranks.to_vec(),
            to: to.to_string(),
            first: None,
        }
    }

    pub fn first(mut self, rank: u8) -> Self {
        self.first = Some(rank);
        self
    }
}

/// Cards from some piles of a group may not go to some piles of this group until the stock or
/// redeal has been used once (St. Helena's foundations).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct FirstRoundBan {
    /// Piles (indices within the group that holds this ban) that refuse the cards.
    pub to: Vec<u16>,
    /// Group the refused cards come from.
    pub from_group: String,
    /// Piles (indices within `from_group`) whose cards are refused.
    pub from: Vec<u16>,
}

/// Rules for some piles of a group that differ from the group's. Fields left out keep the
/// group's value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct PileOverride {
    /// Indices within the group.
    pub piles: Vec<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<Build>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty: Option<EmptyRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moves: Option<MoveUnit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cards: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_cards: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_accept: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty_max_accept: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub non_empty_max_accept: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suit: Option<Suit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty_suit: Option<Suit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
}

impl PileOverride {
    pub fn on(piles: &[u16]) -> PileOverride {
        PileOverride {
            piles: piles.to_vec(),
            ..PileOverride::default()
        }
    }

    pub fn build(mut self, b: Build) -> Self {
        self.build = Some(b);
        self
    }

    pub fn empty(mut self, e: EmptyRule) -> Self {
        self.empty = Some(e);
        self
    }

    pub fn suit(mut self, s: Suit) -> Self {
        self.suit = Some(s);
        self
    }

    pub fn empty_suit(mut self, s: Suit) -> Self {
        self.empty_suit = Some(s);
        self
    }
}

impl GroupRules {
    /// A group with every optional field at its kind's default.
    pub fn new(name: &str, kind: PileKind, count: u16) -> GroupRules {
        GroupRules {
            name: name.to_string(),
            kind,
            count,
            build: None,
            empty: None,
            moves: None,
            max_cards: None,
            min_cards: None,
            max_accept: None,
            accepts_from: None,
            empty_accepts_from: None,
            refill_from: Vec::new(),
            refill_count: None,
            reach: None,
            reach_both_ways: false,
            reach_grid: false,
            accept_whole_from_group: false,
            run_must_fit_build: false,
            move_runs_by: Vec::new(),
            repeat_rank: None,
            dropdown: false,
            from_pile_map: None,
            clear_tops: None,
            first_round_bans: Vec::new(),
            row_start: None,
            replace_on_drop: None,
            compact: false,
            suit: None,
            empty_suit: None,
            exclude_suit: None,
            color: None,
            piles: Vec::new(),
            layout: None,
            complete_runs: false,
            wild: None,
            requires_rank_on_prev: false,
            match_longest_rank: false,
            empty_max_accept: None,
            compact_face_up: false,
            refill_largest: false,
            refill_on_empty: false,
            max_same_rank: None,
            move_from_frontier: None,
            empty_open_after_bases: None,
            empty_open_when_full: None,
            flip_only_last: false,
            final_from_same_index: None,
            lock_build_dir: false,
            no_flip: false,
            refill_same_index: false,
            refill_nearest: false,
            require_valid_base: false,
            swap_bases: None,
            swap_on_waste_match: None,
            supermove_complete_run: false,
            unrestricted_from: None,
            lock_pile_dir: false,
            freeze_when_built: false,
            accept_on_face_down: false,
            one_way_split: None,
            move_face_down_top: false,
            rank_sequence: Vec::new(),
            non_empty_max_accept: None,
            unique_suits: false,
            unique_ranks: false,
            cyclic_ranks: false,
            same_suit_group: false,
            same_rank_group: false,
            clear_when_full: None,
            clear_same_rank: false,
            run_len: None,
            spill_when_hollow: false,
            auto_foundation_rank: None,
            no_build_single_while_stock: false,
            refill_first_face_down: false,
            face_down_while_same_index_non_empty: None,
            accept_any_on_single: false,
            empty_match_suit_of: None,
            push_off_to: Vec::new(),
            push_off_bypasses_accept: false,
            fission_shift: false,
            wild_permissive: false,
            joker_anywhere: false,
            joker_only: false,
            no_jokers: false,
            joker_bomb: false,
            sum_limit: None,
            refill_divert_ranks: Vec::new(),
            min_accept: None,
            from_pile_sets: None,
            flush_at_len: None,
            match_depth_suit: false,
            secondary_stock: None,
            refill_group_on_leave: None,
            refill_self_on_leave: false,
            staging: None,
            pair_flush: Vec::new(),
            tiered_set: None,
            staged_empty: None,
            even_segments: None,
            can_accept_if: None,
            can_empty_accept_if: None,
            can_leave_if: None,
            flip_if: None,
            refill_if: None,
            compact_if: None,
        }
    }

    pub fn build(mut self, by: BuildBy, dir: Dir) -> Self {
        self.build = Some(Build {
            by,
            dir,
            ..Build::default()
        });
        self
    }

    pub fn build_rule(mut self, b: Build) -> Self {
        self.build = Some(b);
        self
    }

    pub fn empty(mut self, e: EmptyRule) -> Self {
        self.empty = Some(e);
        self
    }

    pub fn moves(mut self, m: MoveUnit) -> Self {
        self.moves = Some(m);
        self
    }

    pub fn max_cards(mut self, n: u16) -> Self {
        self.max_cards = Some(n);
        self
    }

    pub fn min_cards(mut self, n: u16) -> Self {
        self.min_cards = Some(n);
        self
    }

    pub fn max_accept(mut self, n: u16) -> Self {
        self.max_accept = Some(n);
        self
    }

    pub fn accepts_from(mut self, groups: &[&str]) -> Self {
        self.accepts_from = Some(groups.iter().map(|s| s.to_string()).collect());
        self
    }

    pub fn empty_accepts_from(mut self, groups: &[&str]) -> Self {
        self.empty_accepts_from = Some(groups.iter().map(|s| s.to_string()).collect());
        self
    }

    pub fn refill_from(mut self, groups: &[&str]) -> Self {
        self.refill_from = groups.iter().map(|s| s.to_string()).collect();
        self
    }

    pub fn refill_count(mut self, n: u16) -> Self {
        self.refill_count = Some(n);
        self
    }

    pub fn suit(mut self, s: Suit) -> Self {
        self.suit = Some(s);
        self
    }

    pub fn empty_suit(mut self, s: Suit) -> Self {
        self.empty_suit = Some(s);
        self
    }

    /// Override rules for some piles of the group.
    pub fn pile(mut self, o: PileOverride) -> Self {
        self.piles.push(o);
        self
    }

    pub fn layout(mut self, l: Layout) -> Self {
        self.layout = Some(l);
        self
    }

    pub fn complete_runs(mut self) -> Self {
        self.complete_runs = true;
        self
    }

    pub fn wild(mut self, wild: bool) -> Self {
        self.wild = Some(wild);
        self
    }

    pub fn requires_rank_on_prev(mut self) -> Self {
        self.requires_rank_on_prev = true;
        self
    }

    pub fn match_longest_rank(mut self) -> Self {
        self.match_longest_rank = true;
        self
    }

    pub fn empty_max_accept(mut self, n: u16) -> Self {
        self.empty_max_accept = Some(n);
        self
    }

    pub fn compact_face_up(mut self) -> Self {
        self.compact_face_up = true;
        self
    }

    pub fn refill_largest(mut self) -> Self {
        self.refill_largest = true;
        self
    }

    pub fn refill_on_empty(mut self) -> Self {
        self.refill_on_empty = true;
        self
    }

    pub fn max_same_rank(mut self, n: u8) -> Self {
        self.max_same_rank = Some(n);
        self
    }

    pub fn flip_only_last(mut self) -> Self {
        self.flip_only_last = true;
        self
    }

    pub fn final_from_same_index(mut self, group: &str) -> Self {
        self.final_from_same_index = Some(group.to_string());
        self
    }

    pub fn lock_build_dir(mut self) -> Self {
        self.lock_build_dir = true;
        self
    }

    pub fn no_flip(mut self) -> Self {
        self.no_flip = true;
        self
    }

    pub fn refill_same_index(mut self) -> Self {
        self.refill_same_index = true;
        self
    }

    pub fn refill_nearest(mut self) -> Self {
        self.refill_nearest = true;
        self
    }

    pub fn require_valid_base(mut self) -> Self {
        self.require_valid_base = true;
        self
    }

    pub fn swap_bases(mut self, mode: SwapBases) -> Self {
        self.swap_bases = Some(mode);
        self
    }

    pub fn swap_on_waste_match(mut self, adjacency: Adjacency) -> Self {
        self.swap_on_waste_match = Some(adjacency);
        self
    }

    pub fn supermove_complete_run(mut self) -> Self {
        self.supermove_complete_run = true;
        self
    }

    pub fn unrestricted_from(mut self, groups: &[&str]) -> Self {
        self.unrestricted_from = Some(groups.iter().map(|s| s.to_string()).collect());
        self
    }

    pub fn lock_pile_dir(mut self) -> Self {
        self.lock_pile_dir = true;
        self
    }

    pub fn freeze_when_built(mut self) -> Self {
        self.freeze_when_built = true;
        self
    }

    pub fn rank_sequence(mut self, ranks: &[u8]) -> Self {
        self.rank_sequence = ranks.to_vec();
        self
    }

    pub fn accept_any_on_single(mut self) -> Self {
        self.accept_any_on_single = true;
        self
    }

    pub fn empty_match_suit_of(mut self, group: &str) -> Self {
        self.empty_match_suit_of = Some(group.to_string());
        self
    }

    pub fn push_off_to(mut self, groups: &[&str]) -> Self {
        self.push_off_to = groups.iter().map(|s| s.to_string()).collect();
        self
    }

    pub fn push_off_bypasses_accept(mut self) -> Self {
        self.push_off_bypasses_accept = true;
        self
    }

    pub fn fission_shift(mut self) -> Self {
        self.fission_shift = true;
        self
    }

    pub fn wild_permissive(mut self) -> Self {
        self.wild_permissive = true;
        self
    }

    pub fn joker_anywhere(mut self) -> Self {
        self.joker_anywhere = true;
        self
    }

    pub fn joker_only(mut self) -> Self {
        self.joker_only = true;
        self
    }

    pub fn no_jokers(mut self) -> Self {
        self.no_jokers = true;
        self
    }

    pub fn refill_divert_ranks(mut self, ranks: &[u8]) -> Self {
        self.refill_divert_ranks = ranks.to_vec();
        self
    }

    pub fn sum_limit(mut self, s: SumLimit) -> Self {
        self.sum_limit = Some(s);
        self
    }

    pub fn joker_bomb(mut self) -> Self {
        self.joker_bomb = true;
        self
    }

    pub fn min_accept(mut self, n: u16) -> Self {
        self.min_accept = Some(n);
        self
    }

    pub fn from_pile_sets(mut self, sets: FromPileSets) -> Self {
        self.from_pile_sets = Some(sets);
        self
    }

    pub fn flush_at_len(mut self, flush: FlushAtLen) -> Self {
        self.flush_at_len = Some(flush);
        self
    }

    pub fn match_depth_suit(mut self) -> Self {
        self.match_depth_suit = true;
        self
    }

    pub fn secondary_stock(mut self, s: SecondaryStock) -> Self {
        self.secondary_stock = Some(s);
        self
    }

    pub fn pair_flush(mut self, flush: PairFlush) -> Self {
        self.pair_flush.push(flush);
        self
    }

    pub fn tiered_set(mut self, t: TieredSet) -> Self {
        self.tiered_set = Some(t);
        self
    }

    pub fn staged_empty(mut self, s: StagedEmpty) -> Self {
        self.staged_empty = Some(s);
        self
    }

    pub fn even_segments(mut self, separator_from: u8) -> Self {
        self.even_segments = Some(separator_from);
        self
    }

    pub fn staging(mut self, staging: Staging) -> Self {
        self.staging = Some(staging);
        self
    }

    pub fn refill_group_on_leave(mut self, refill: LeaveRefill) -> Self {
        self.refill_group_on_leave = Some(refill);
        self
    }

    pub fn can_accept_if(mut self, cond: Cond) -> Self {
        self.can_accept_if = Some(cond);
        self
    }

    pub fn can_empty_accept_if(mut self, cond: Cond) -> Self {
        self.can_empty_accept_if = Some(cond);
        self
    }

    pub fn can_leave_if(mut self, cond: Cond) -> Self {
        self.can_leave_if = Some(cond);
        self
    }

    pub fn flip_if(mut self, cond: Cond) -> Self {
        self.flip_if = Some(cond);
        self
    }

    pub fn refill_if(mut self, cond: Cond) -> Self {
        self.refill_if = Some(cond);
        self
    }

    pub fn compact_if(mut self, cond: Cond) -> Self {
        self.compact_if = Some(cond);
        self
    }
}

/// How cards are built on one another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Build {
    pub by: BuildBy,
    #[serde(default)]
    pub dir: Dir,
    /// The sequence wraps: king to ace and ace to king.
    #[serde(default, skip_serializing_if = "is_false")]
    pub wrap: bool,
    /// Ranks between consecutive cards (default 1).
    #[serde(default = "one_u8", skip_serializing_if = "is_one_u8")]
    pub step: u8,
    /// Per-suit override of `step`, keyed by the suit of the lower card (the build step of a
    /// suit-matched build differing by suit). Suits not listed use `step`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suit_steps: Vec<(Suit, u8)>,
    /// Nothing may be built on cards of these ranks (Golf: kings).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_ranks: Vec<u8>,
    /// With a stripped pack: ranks that are not adjacent to the pack rank just below them
    /// (an ace-and-7-to-king pack: `[7]`). Applies to `step` 1 builds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gap_ranks: Vec<u8>,
    /// Pairs of ranks that also build on each other, in either order, whatever the direction
    /// (Striptease: jack and king).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_pairs: Vec<(u8, u8)>,
    /// `(under, over)` rank pairs that also build, in that order only, whatever the direction
    /// (Napoleon's Tomb: a six goes on an ace).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_over: Vec<(u8, u8)>,
    /// `(under, over)` rank pairs that never build, in that order, though the step would allow
    /// them (an ace never goes on a three in a step-2 build).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_over: Vec<(u8, u8)>,
    /// With `by: suit_cycle`: the suits in the order they follow each other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suit_cycle: Vec<Suit>,
}

impl Build {
    /// Build `by` a suit or colour relation in direction `dir`, one rank at a time.
    pub fn new(by: BuildBy, dir: Dir) -> Build {
        Build {
            by,
            dir,
            ..Build::default()
        }
    }

    pub fn wrap(mut self) -> Self {
        self.wrap = true;
        self
    }

    pub fn step(mut self, step: u8) -> Self {
        self.step = step;
        self
    }

    pub fn suit_steps(mut self, steps: &[(Suit, u8)]) -> Self {
        self.suit_steps = steps.to_vec();
        self
    }

    pub fn blocked_ranks(mut self, ranks: &[u8]) -> Self {
        self.blocked_ranks = ranks.to_vec();
        self
    }

    pub fn suit_cycle(mut self, suits: &[Suit]) -> Self {
        self.suit_cycle = suits.to_vec();
        self
    }

    pub fn gap_ranks(mut self, ranks: &[u8]) -> Self {
        self.gap_ranks = ranks.to_vec();
        self
    }
}

impl Default for Build {
    fn default() -> Self {
        Build {
            by: BuildBy::None,
            dir: Dir::Down,
            wrap: false,
            step: 1,
            suit_steps: Vec::new(),
            blocked_ranks: Vec::new(),
            gap_ranks: Vec::new(),
            extra_pairs: Vec::new(),
            extra_over: Vec::new(),
            not_over: Vec::new(),
            suit_cycle: Vec::new(),
        }
    }
}

/// The suit or colour relation between a card and the card placed on it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum BuildBy {
    /// Nothing may be built.
    None,
    /// Any suit.
    Any,
    /// Same suit.
    Suit,
    /// Alternate colours.
    Alternate,
    /// Same colour.
    SameColor,
    /// Any suit but the same one.
    OtherSuit,
    /// The same suit or the same rank (Accordion; pair with `dir: any`).
    SuitOrRank,
    /// Same rank of any suit, or same suit following `dir`.
    SuitOrSameRank,
    /// The suit that follows the one below in `Build::suit_cycle` (Following: spades, hearts,
    /// clubs, diamonds, and round again).
    SuitCycle,
    /// A card goes on another of the same suit that is one rank below it, on one of the same
    /// colour and another suit that is one rank above it, or on one of the same rank and the
    /// other colour; ranks wrap round the pack (Sticko). `dir` is ignored.
    RankSuitColor,
    /// A chain through every suit: a card goes on another of the same suit that is one rank
    /// below it, except that the first rank goes on the last rank of the suit before it in
    /// `Build::suit_cycle`. Needs `dir: up` and `wrap`.
    SuitChain,
}

/// Rank direction from a card to the card placed on it.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Dir {
    #[default]
    Down,
    Up,
    /// Up or down.
    Either,
    /// Same rank.
    Same,
    /// Any rank at all (a pile that takes anything, subject to `by`).
    Any,
    /// Any strictly higher rank in the pack's rank sequence (no wrap).
    UpAny,
    /// Any strictly lower rank in the pack's rank sequence (no wrap).
    DownAny,
    /// Same rank or one step down.
    DownOrSame,
    /// The card's position in the pack's ranks is double the one below it, plus one, modulo the
    /// number of ranks (Doublets: A 2 4 8 3 6 Q J 9 5 T 7 A).
    DoubleUp,
    /// The card's position in the pack's ranks mirrors the one below it: the first on the last,
    /// the second on the second last, and so on (Eiffel Tower: A on K, 2 on Q, 7 on 7).
    Mirror,
}

/// What an empty pile accepts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EmptyRule {
    /// Nothing.
    None,
    /// Any card (or any movable unit).
    Any,
    /// Only a card of this rank (13 for "kings only").
    Rank(u8),
    /// Only a card whose rank is in this list (e.g. `[1, 13]` for Ace or King).
    Ranks(Vec<u8>),
    /// Only a card of the rank turned up by the deal (Canfield). See
    /// [`DealStep::set_base`](super::DealStep::set_base).
    DealtBase,
    /// Only the card this many places after the rank turned up by the deal, going round the
    /// pack's ranks: `-1` is the rank below the base (Penguin's columns, which take the card
    /// that would sit under the foundations' base). See
    /// [`DealStep::set_base`](super::DealStep::set_base).
    DealtBaseOffset(i8),
    /// In a grid: a card that could be built (by this pile's build rule) on the top card of
    /// the pile to the left; in the first column, a card of rank `first` (Montana's gaps).
    AfterLeft { first: u8 },
    /// In a grid: like [`EmptyRule::AfterLeft`], or a card that the top card of the pile to the
    /// right (if any) could be built on. When `first == 0`, column 0 has no fixed base rank and
    /// only accepts a card matching its right neighbour.
    AfterNeighbor { first: u8 },
    /// A card whose rank is `offset` places after the top card of the pile at the same index in
    /// `group`, wrapping around the pack's rank sequence.
    AfterPile { group: String, offset: i8 },
    /// Any card if every pile in this group is empty; otherwise only a card matching the bottom
    /// card's rank of the first non-empty pile in this group.
    SameBase,
    /// In a ring of piles (the group's last pile is followed by its first): a card that could be
    /// built on the top card of the pile before it, or a card that the top card of the pile after
    /// it could be built on (Maze). `left_extra` lists `(under, over)` rank pairs, of any suit,
    /// that also let a card go after the pile before it (Maze: an ace after a queen).
    AfterRing {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        left_extra: Vec<(u8, u8)>,
    },
    /// A card whose rank is `offset` places after the bottom card of `group[pile]`, wrapping
    /// around the pack's rank sequence (rejects if `group[pile]` is empty).
    AfterPileBottom {
        group: String,
        pile: u16,
        offset: i8,
    },
    /// Any card whose rank is not in this list.
    ExceptRanks(Vec<u8>),
}

/// Which cards may leave a pile together.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MoveUnit {
    /// No card may leave.
    None,
    /// The top card only.
    Top,
    /// Any built sequence (by this group's build rule) from the top.
    Run,
    /// Any built sequence from the top whose cards are all one suit (Spider).
    SuitRun,
    /// Any number of face-up cards from the top, built or not (Yukon).
    AnyFaceUp,
    /// A built sequence, as long as free cells and empty piles would allow moving it one card at
    /// a time (FreeCell's "supermove"): (empty cells + 1) × 2^(empty piles).
    Supermove,
    /// Only the whole pile, all face up.
    Whole,
    /// Either the top card alone, or the whole pile when all face up and built in sequence.
    TopOrWhole,
    /// Any built sequence from the top whose cards alternate in colour.
    AltColorRun,
    /// Any built sequence from the top whose cards are all one colour.
    SameColorRun,
    /// Any built same-suit sequence or any equal-rank run from the top.
    SuitRunOrSameRank,
    /// Any run of one suit whose ranks are consecutive, from the top (for piles that build more
    /// loosely than they move).
    SuitSequence,
    /// Any single card of the pile, whatever its depth (a pile spread out so every card shows).
    /// Cards other than the top are moved by a pick step naming their position.
    AnySingle,
}

/// Overlapping piles: a pile is playable only once every pile covering it is empty.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Layout {
    /// A triangle with `rows` rows (row r has r + 1 piles); each pile is covered by the two
    /// below it. Group count must be rows × (rows + 1) / 2.
    Pyramid { rows: u16 },
    /// Three peaks of 3 rows each over a base row of 10 (28 piles).
    TriPeaks,
    /// Explicit: `covered_by[i]` lists the piles (indices within the group) covering pile i.
    Covers { covered_by: Vec<Vec<u16>> },
    /// Rows of `columns` piles, read left to right (gap games: Montana). Nothing covers
    /// anything; the layout gives each pile a left neighbour.
    Grid { columns: u16 },
    /// Grid of `columns` piles per row where pile `i` is blocked iff both its vertical neighbours
    /// (`i - columns` and `i + columns`) are non-empty.
    GridVertical { columns: u16 },
    /// Grid of `columns` piles per row where pile `i` is movable iff `i + columns` is out of
    /// bounds or empty, and accepts a card iff `i` is non-empty and vertically isolated.
    GridBottomOpen { columns: u16 },
}

/// Which grid positions count as neighbours.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Adjacency {
    /// Horizontally, vertically or diagonally next to each other (Monte Carlo).
    Eight,
    /// Horizontally or vertically next to each other.
    Four,
    /// Anywhere in the same row or the same column (Quatorze).
    SameLine,
}
