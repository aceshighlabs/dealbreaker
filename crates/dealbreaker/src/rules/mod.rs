//! The rules model: a game is described as data.
//!
//! A [`Rules`] value names the pack, the groups of piles on the table (tableau, foundations,
//! cells, reserves, stock, waste), what each pile accepts and lets go, how the stock deals, how
//! the cards are dealt at the start, any card-removal mechanic (Pyramid's pairs, Aces Up's
//! discards), and what counts as a win.
//!
//! Every field that has a sensible default for its pile kind may be left out, so most games are
//! a dozen lines of JSON. The presets in [`crate::presets`] are written with the same types.

pub mod cond;
pub mod deal;
pub mod group;
pub mod migrate;
pub mod stock;

pub use cond::*;
pub use deal::*;
pub use group::*;
pub use stock::*;

use serde::{Deserialize, Serialize};

use crate::card::Suit;

/// Accepts an optional `"$schema"` metadata string in JSON files and ignores it.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct IgnoredSchema;

impl Serialize for IgnoredSchema {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_none()
    }
}

impl<'de> Deserialize<'de> for IgnoredSchema {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let _: Option<String> = Option::deserialize(d)?;
        Ok(IgnoredSchema)
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for IgnoredSchema {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        std::borrow::Cow::Borrowed("SchemaUri")
    }

    fn json_schema(gen: &mut schemars::SchemaGenerator) -> schemars::Schema {
        <Option<String>>::json_schema(gen)
    }
}

/// A complete description of one solitaire game.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Rules {
    /// Optional JSON Schema URI for editor validation (ignored by the solver).
    #[serde(rename = "$schema", default, skip_serializing)]
    _schema: IgnoredSchema,
    /// Human-readable name, e.g. "FreeCell".
    pub name: String,
    #[serde(default, skip_serializing_if = "is_default_pack")]
    pub pack: Pack,
    /// The piles on the table, in groups of identical piles.
    pub groups: Vec<GroupRules>,
    /// How the stock deals. Needs a group of kind `stock`. A stock without these rules only
    /// feeds refills (`refill_from`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock: Option<StockRules>,
    /// Gathering the tableau and dealing it out again, as a player action (Cruel, La Belle
    /// Lucie, Montana). Can't be combined with `stock`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redeal: Option<RedealRules>,
    /// The opening deal, step by step. Cards come off a shuffled pack.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deal: Vec<DealStep>,
    /// Card-removal mechanics, for games that discard cards instead of (or as well as)
    /// building. One object or a list.
    #[serde(
        default,
        deserialize_with = "one_or_many",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub removal: Vec<RemovalRules>,
    /// Points for the position, for games played for a score (Poker Squares).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<ScoreRules>,
    #[serde(default, skip_serializing_if = "is_default_win")]
    pub win: WinRule,
    /// Turn up a face-down card when it becomes the top of an uncovered pile. Default true.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub auto_flip: bool,
    /// Let the solver play cards to foundations automatically when it can prove nothing could
    /// ever need to be built on them. Sound for in-suit foundations; default true.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub safe_autoplay: bool,
    /// Tuning for the solver's heuristic. Changes how fast a win is found, never whether a
    /// position is judged winnable.
    #[serde(default, skip_serializing_if = "SearchHints::is_default")]
    pub search: SearchHints,
    /// Opening choice of the foundation base rank: before a base rank is set, only a single-card
    /// move from this group to a foundation is legal, and its rank becomes the base rank.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choose_base: Option<ChooseBase>,
    /// A latch that a move from the stock pile resets: afterwards it is set if the stock is empty
    /// or no pile of this group is empty, and clear otherwise. Removals with `needs_latch` work
    /// only while it is set (Camelot: pairs come off only once the grid is full or the stock is
    /// out, and the latch stays set until the next card is played from the stock).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latch_group: Option<String>,
    /// Cards put on top of the shuffled pack before dealing, in the order they are dealt
    /// (Royal Marriage: the queen of hearts first). Only for seeded deals.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deck_first: Vec<CardRef>,
    /// Shuffle each copy of the pack on its own, so one whole pack is dealt before the next
    /// (Microbe). Only for seeded deals.
    #[serde(default, skip_serializing_if = "is_false")]
    pub separate_decks: bool,
    /// Cards put at the bottom of the shuffled pack before dealing, in the order they are dealt
    /// (Royal Marriage: the king of hearts last). Only for seeded deals.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deck_last: Vec<CardRef>,
    /// Move the first card of this rank in the shuffled pack to the bottom, so it is dealt last.
    /// Only for seeded deals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck_last_rank: Option<u8>,
    /// Two general-purpose counters that rules can update on events and test in conditions
    /// (see [`AuxRules`]). Games that use them are never auto-played or talon-compressed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aux: Option<AuxRules>,
    /// A move that takes the second card from the top of a pile (see [`ExtractSecond`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract_second: Option<ExtractSecond>,
    /// Rounds of cribbage play: hands discard to a crib, a starter is turned, and the points add
    /// up across rounds (see [`RoundRules`]). Needs stock rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rounds: Option<RoundRules>,
}

/// A card named by suit and rank.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CardRef {
    pub suit: Suit,
    /// 1 = ace, 13 = king.
    pub rank: u8,
}

/// Rules for choosing the foundation base rank on the opening move.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ChooseBase {
    /// Group whose cards may be played to a foundation to choose the base rank.
    pub from: String,
    /// Immediately deal one card from the stock to the emptied source pile after the choice.
    #[serde(default)]
    pub refill_from_stock: bool,
    /// Immediately deal one card from the stock to the waste after the choice.
    #[serde(default)]
    pub deal_waste: bool,
    /// Until the base is chosen, only foundation plays are restricted (to one card from `from`);
    /// every other move and the stock stay open (Nine Across).
    #[serde(default)]
    pub free_moves: bool,
    /// A second group whose cards may also be played to a foundation to choose the base.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub also_from: Option<String>,
    /// Groups whose cards cannot move (and, for the stock, cannot be dealt) until the base is
    /// chosen, even with `free_moves`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lock_until_base: Vec<String>,
}

impl ChooseBase {
    pub fn from(group: &str) -> ChooseBase {
        ChooseBase {
            from: group.to_string(),
            refill_from_stock: false,
            deal_waste: false,
            free_moves: false,
            also_from: None,
            lock_until_base: Vec::new(),
        }
    }
}

/// Heuristic weights and search tuning. They change how fast the solver finds a win (or how
/// soon it gives up), never whether a position is judged winnable. Every field has a neutral
/// default.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
#[non_exhaustive]
pub struct SearchHints {
    /// Cost of each card still to go home, or each step still missing from the win (default 4).
    pub progress_weight: u32,
    /// Cost of each face-down card (default 2).
    pub down_weight: u32,
    /// Cost of each card out of sequence in a building pile, and of each such pile in use
    /// (default 1).
    pub disorder_weight: u32,
    /// Cost of a card resting on a card its foundation needs sooner (default 1).
    pub blocker_weight: u32,
    /// Cost of each card in a free cell (default 1).
    pub cell_weight: u32,
    /// Cost of each card still in a stock that deals to the tableau (default 1).
    pub stock_weight: u32,
    /// Percent of the budget the default strategy spends on its fast, pruned best-first phase
    /// before the sound depth-first search (default 50).
    pub fast_share: u32,
}

impl Default for SearchHints {
    fn default() -> Self {
        SearchHints {
            progress_weight: 4,
            down_weight: 2,
            disorder_weight: 1,
            blocker_weight: 1,
            cell_weight: 1,
            stock_weight: 1,
            fast_share: 50,
        }
    }
}

impl Rules {
    /// Rules with a name, pack, groups and deal; everything else at its default (no stock
    /// rules, redeal, removal or score; won with every card on a foundation). Set the other
    /// fields directly.
    pub fn new(name: &str, pack: Pack, groups: Vec<GroupRules>, deal: Vec<DealStep>) -> Rules {
        Rules {
            _schema: IgnoredSchema,
            name: name.to_string(),
            pack,
            groups,
            stock: None,
            redeal: None,
            deal,
            removal: Vec::new(),
            score: None,
            win: WinRule::AllOnFoundations,
            auto_flip: true,
            safe_autoplay: true,
            search: SearchHints::default(),
            choose_base: None,
            latch_group: None,
            deck_first: Vec::new(),
            separate_decks: false,
            deck_last: Vec::new(),
            deck_last_rank: None,
            aux: None,
            extract_second: None,
            rounds: None,
        }
    }
}

impl SearchHints {
    pub fn is_default(&self) -> bool {
        *self == SearchHints::default()
    }
}

pub(super) fn yes() -> bool {
    true
}

pub(super) fn one() -> u16 {
    1
}

/// The cards in play.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Pack {
    /// Copies of each (suit, rank) card. Two-pack games use 2; one-suit Spider uses 8.
    #[serde(default = "one_u8", skip_serializing_if = "is_one_u8")]
    pub copies: u8,
    /// Suits in use. Default: all four.
    #[serde(default = "all_suits", skip_serializing_if = "is_all_suits")]
    pub suits: Vec<Suit>,
    /// Ranks in use, in sequence order: building goes from each rank to the next one in this
    /// list. Default `[1..=13]` (ace low). Aces high is `[2, 3, …, 13, 1]`; a stripped pack
    /// leaves ranks out.
    #[serde(default = "all_ranks", skip_serializing_if = "is_all_ranks")]
    pub ranks: Vec<u8>,
    /// Jokers in play, in all (not per copy). Jokers are wild: see [`GroupRules::wild`],
    /// [`RemovalKind`] and [`Hands`] for what they stand for where.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub jokers: u8,
}

pub(super) fn is_false(b: &bool) -> bool {
    !*b
}

pub(super) fn is_true(b: &bool) -> bool {
    *b
}

pub(super) fn is_zero_u8(n: &u8) -> bool {
    *n == 0
}

pub(super) fn is_zero_u16(n: &u16) -> bool {
    *n == 0
}

pub(super) fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

pub(super) fn is_one_u8(n: &u8) -> bool {
    *n == 1
}

pub(super) fn is_one_u16(n: &u16) -> bool {
    *n == 1
}

fn is_default_pack(p: &Pack) -> bool {
    *p == Pack::default()
}

fn is_default_win(w: &WinRule) -> bool {
    *w == WinRule::AllOnFoundations
}

fn is_all_suits(s: &[Suit]) -> bool {
    s == Suit::ALL
}

fn is_all_ranks(r: &[u8]) -> bool {
    r.len() == 13 && r.iter().enumerate().all(|(i, &x)| x == (i + 1) as u8)
}

pub(super) fn one_u8() -> u8 {
    1
}

fn all_suits() -> Vec<Suit> {
    Suit::ALL.to_vec()
}

fn all_ranks() -> Vec<u8> {
    (1..=13).collect()
}

impl Default for Pack {
    fn default() -> Self {
        Pack {
            copies: 1,
            suits: all_suits(),
            ranks: all_ranks(),
            jokers: 0,
        }
    }
}

impl Pack {
    /// One copy of each card of these suits and ranks (ranks in sequence order), no jokers.
    pub fn new(suits: &[Suit], ranks: &[u8]) -> Pack {
        Pack {
            copies: 1,
            suits: suits.to_vec(),
            ranks: ranks.to_vec(),
            jokers: 0,
        }
    }

    /// `n` copies of every card.
    pub fn with_copies(mut self, n: u8) -> Pack {
        self.copies = n;
        self
    }

    pub fn decks(n: u8) -> Pack {
        Pack {
            copies: n,
            ..Pack::default()
        }
    }

    /// Cards in the pack, jokers included.
    pub fn len(&self) -> usize {
        self.copies as usize * self.suits.len() * self.ranks.len() + self.jokers as usize
    }

    /// Add `n` jokers.
    pub fn with_jokers(mut self, n: u8) -> Pack {
        self.jokers = n;
        self
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Accept `"x"` or `["x", "y"]` (or one object or a list of them).
pub(super) fn one_or_many<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany<T> {
        One(T),
        Many(Vec<T>),
    }
    Ok(match OneOrMany::<T>::deserialize(d)? {
        OneOrMany::One(t) => vec![t],
        OneOrMany::Many(v) => v,
    })
}

/// Card-removal mechanics.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct RemovalRules {
    pub kind: RemovalKind,
    /// Groups whose playable top cards may be removed.
    pub from: Vec<String>,
    /// Group (its first pile) the removed cards go to.
    pub to: String,
    /// Cards must be neighbours in their grid (all from one grid group).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adjacent: Option<Adjacency>,
    /// Cards of these ranks never take part in a removal (Aces Square's aces).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_ranks: Vec<u8>,
    /// The removal works only while the rules' latch is set.
    #[serde(default, skip_serializing_if = "is_false")]
    pub needs_latch: bool,
    /// Minimum number of consecutive piles for [`RemovalKind::ContiguousSumMultiple`] (default: 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_len: Option<u8>,
    /// Maximum rank sum for [`RemovalKind::ContiguousSumMultiple`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_sum: Option<u8>,
    /// Count J/Q/K as 10 in [`RemovalKind::ContiguousSumMultiple`].
    #[serde(default, skip_serializing_if = "is_false")]
    pub face_ten: bool,
}

impl RemovalRules {
    /// Remove cards of `kind` from the playable tops of `from` to `to`'s first pile.
    pub fn new(kind: RemovalKind, from: &[&str], to: &str) -> RemovalRules {
        RemovalRules {
            kind,
            from: from.iter().map(|s| s.to_string()).collect(),
            to: to.to_string(),
            adjacent: None,
            exclude_ranks: Vec::new(),
            needs_latch: false,
            min_len: None,
            max_sum: None,
            face_ten: false,
        }
    }
}

/// Jokers are wild in removals: a joker pairs with any card (another joker too) and stands for
/// any one rank of a set. `lower_of_suit` ignores them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RemovalKind {
    /// Remove two playable cards whose ranks add up to `total` (Pyramid: 13), or one card
    /// whose rank is listed in `alone` (Pyramid: kings).
    PairsSum {
        total: u8,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        alone: Vec<u8>,
    },
    /// Remove a playable card when another playable card is of the same suit and higher in the
    /// pack's rank order (Aces Up).
    LowerOfSuit,
    /// Remove two playable cards of the same rank (Nestor, Simple Pairs).
    SameRank,
    /// Remove playable cards whose ranks are exactly this set, together (Elevens' J-Q-K).
    RankSet { ranks: Vec<u8> },
    /// Remove two playable cards in the same group whose pile indices differ by one of
    /// `distances`, when they match in suit or rank.
    ReachSuitOrRank { distances: Vec<u16> },
    /// Remove `1..=max_len` consecutive non-empty piles in a group when the piles immediately
    /// before and after the run match in suit or rank.
    BetweenMatch { max_len: u8 },
    /// Remove `1..=max_len` (or `min_len..=max_len` when [`RemovalRules::min_len`] is set)
    /// consecutive non-empty piles in a group when the sum of their ranks (with J/Q/K counting as
    /// 10 if [`RemovalRules::face_ten`] is set) is a multiple of `divisor` (and at most
    /// [`RemovalRules::max_sum`], if set).
    ContiguousSumMultiple { divisor: u8, max_len: u8 },
    /// Remove two playable cards of the same rank when that rank is listed in `ranks`.
    SameRankIn { ranks: Vec<u8> },
    /// Remove two playable cards whose ranks differ by one of `distances` (Cheops: 0 or 1,
    /// Neptune: 1), counting ace as 1 and king as 13 with no wrap.
    RankDistance { distances: Vec<u8> },
    /// Remove two playable cards of different suits whose ranks add up to `total` (Exit's
    /// queen and king).
    PairsSumOtherSuit { total: u8 },
    /// Remove two playable cards of the same suit.
    SameSuit,
    /// Remove two playable cards of the same suit whose ranks add up to `total` (Suit Elevens).
    PairsSumSameSuit { total: u8 },
}

/// When the game is won.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum WinRule {
    /// Every card is on a foundation.
    #[default]
    AllOnFoundations,
    /// These groups are empty (Pyramid, Golf, TriPeaks: the tableau).
    Empty(Vec<String>),
    /// These piles (indices within `group`) are empty and every group in `empty` is empty
    /// (Camelot: the middle four cells and the stock).
    PilesEmpty {
        group: String,
        piles: Vec<u16>,
        empty: Vec<String>,
    },
    /// A group holds at least this many cards (Aces Up: 48 discarded).
    Count { group: String, cards: u16 },
    /// A group holds at least this many cards and every group in `empty` is empty.
    CountAndEmpty {
        group: String,
        cards: u16,
        empty: Vec<String>,
    },
    /// A group holds at least `cards` cards and every pile of `spread` holds at most one card.
    CountAndSpread {
        group: String,
        cards: u16,
        spread: String,
    },
    /// At most this many piles of a group hold cards (Accordion: 1).
    AtMostPiles { group: String, piles: u16 },
    /// Every row of a grid group holds a built sequence from its first column, `length` cards
    /// long (default: one less than the row), starting with the rank its first column takes
    /// (Montana).
    Rows {
        group: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        length: Option<u16>,
    },
    /// The position scores at least this many points (see [`Rules::score`]).
    Score { at_least: u32 },
    /// A round has been scored and the points of all rounds so far reach this many (see
    /// [`Rules::rounds`]).
    RoundScore { at_least: u32 },
    /// Every pile in `group` holds `max_cards` cards with a bottom card satisfying its `empty` rule.
    AllFull { group: String },
    /// The grid of the score rules is full and every row scores at least this many points, each
    /// on its own (Maverick: every row a straight or better).
    EachRowScore { at_least: u32 },
    /// The first `red` piles of `group` hold only red cards and the rest only black ones (Fire and
    /// Ice).
    ColorSplit { group: String, red: u16 },
    /// Like [`WinRule::Rows`], but checks each row's ordered prefix using `build` instead of the
    /// group's build rule.
    RowsBuilt {
        group: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        length: Option<u16>,
        build: Build,
    },
    /// Every pile of `group` holds exactly one card, the one the pack's order gives it: pile `i`
    /// takes suit `pack.suits[i / n]` and rank `pack.ranks[i % n]`, `n` being the number of ranks
    /// (the group must have one pile per card of a single copy of the pack).
    PackOrder { group: String },
    /// Every non-empty pile of `group` (or the single pile at `pile`) satisfies optional `length`
    /// and `build` sequence checks, and every group in `empty` is empty.
    PilesBuilt {
        group: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        length: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        build: Option<Build>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        empty: Vec<String>,
        /// Require at least one non-empty pile in `group`.
        #[serde(default, skip_serializing_if = "is_false")]
        non_empty: bool,
        /// Check only this 0-based pile index within `group` (it must be non-empty if `length` or
        /// `non_empty` is set).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pile: Option<u16>,
        /// Every non-empty pile must start (at its bottom) with a card of this rank.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bottom: Option<u8>,
    },
    /// The cards of a ring of single-card piles form `runs` runs of `length` cards, each one suit
    /// from the first rank up, with no gap inside a run (Maze: four runs from ace to queen).
    /// Reading the cards round the ring, starting from the first ace, each run starts with an ace.
    RingRuns {
        group: String,
        runs: u16,
        length: u16,
    },
    /// Every group in `empty` is empty and every non-empty pile in `group` (a grid group) is
    /// vertically isolated (no non-empty pile directly above or below it in the grid).
    AllIsolated {
        group: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        empty: Vec<String>,
    },
    /// `discard` holds at least `cards` cards and the first pile of `group` holds the target card
    /// chosen at deal time (stored as its face index in `aux[0]`, chosen from the pack excluding
    /// cards initially on the first `exclude_piles` piles of `group`).
    TargetCard {
        group: String,
        discard: String,
        cards: u16,
        #[serde(default, skip_serializing_if = "is_zero_u16")]
        exclude_piles: u16,
    },
}

/// Rounds of cribbage play, scored one round at a time.
///
/// A round starts when the stock deals: `crib_down` cards go face down on the first piles of
/// the crib, then one card on each of the first `hand_size` piles of the first hand. The player
/// moves cards from a hand into the crib (a card leaves the hand only while no later hand has
/// been dealt). When the crib is full and the first `keep` piles of every hand hold cards, the
/// round is scored by itself: the crib is turned face up, the top card of the stock becomes the
/// starter (on the `starter` pile), and the crib and each hand are scored as cribbage hands
/// with that starter. The points, and `heels` if the starter is a jack, are added to a running
/// total kept in counter 0. The stock deals again only once a round has been scored and the
/// stock holds enough for another; that deal first sweeps the previous round to the `discard`
/// pile (the last hand's piles last to first, then the first hand's, then the crib's, then the
/// starter) and starts the next. Counter 0 of [`Rules::aux`] is the running total, so the
/// position hashes it; don't combine with `aux` rules. Piles of these groups aren't symmetric.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct RoundRules {
    /// The crib: a group of single-card piles.
    pub crib: String,
    /// The hands (one or two groups of single-card piles), in the order they are dealt.
    pub hands: Vec<String>,
    /// A single-pile group for the starter.
    pub starter: String,
    /// A single-pile group the finished rounds are swept into.
    pub discard: String,
    /// Cards dealt face down to the crib at the start of a round (default 0).
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub crib_down: u16,
    /// Cards dealt to each hand (default 6).
    #[serde(default = "six", skip_serializing_if = "is_six")]
    pub hand_size: u16,
    /// Piles of each hand that must hold a card for a round to be scored (default 4).
    #[serde(default = "four", skip_serializing_if = "is_four")]
    pub keep: u16,
    /// With two hands: the second is dealt as soon as exactly this many of the crib's first
    /// piles hold cards and the others are empty.
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub next_hand_after: u16,
    #[serde(default, skip_serializing_if = "CribbagePoints::is_standard")]
    pub points: CribbagePoints,
}

fn six() -> u16 {
    6
}
fn is_six(n: &u16) -> bool {
    *n == 6
}
fn four() -> u16 {
    4
}
fn is_four(n: &u16) -> bool {
    *n == 4
}

impl RoundRules {
    /// Rounds with one hand of six cards, four kept, and no cards dealt to the crib.
    pub fn new(crib: &str, hand: &str, starter: &str, discard: &str) -> RoundRules {
        RoundRules {
            crib: crib.to_string(),
            hands: vec![hand.to_string()],
            starter: starter.to_string(),
            discard: discard.to_string(),
            crib_down: 0,
            hand_size: 6,
            keep: 4,
            next_hand_after: 0,
            points: CribbagePoints::default(),
        }
    }

    /// Add a second hand, dealt once `after` cards have gone into the crib.
    pub fn second_hand(mut self, hand: &str, after: u16) -> Self {
        self.hands.push(hand.to_string());
        self.next_hand_after = after;
        self
    }

    pub fn crib_down(mut self, n: u16) -> Self {
        self.crib_down = n;
        self
    }
}

/// How a position is scored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ScoreRules {
    /// A grid group. Each of its rows and each of its columns is scored as a hand.
    pub group: String,
    pub hands: Hands,
}

impl ScoreRules {
    /// Score each row and column of the grid group `group` as a hand.
    pub fn new(group: &str, hands: Hands) -> ScoreRules {
        ScoreRules {
            group: group.to_string(),
            hands,
        }
    }
}

/// How a hand (the cards in one row or column) scores.
///
/// A joker in a hand counts as whichever card scores that hand best. Each hand is valued on its
/// own, so a joker shared by a row and a column (or a joker starter) may stand for different
/// cards in each.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Hands {
    /// As a poker hand: its best five-card poker combination. Straights and flushes need five
    /// cards; pairs and sets count in a line of any length.
    Poker(PokerTable),
    /// As a cribbage hand, together with a shared starter card (Cribbage Squares).
    Cribbage(CribbageRules),
}

/// Cribbage scoring. Each line is a hand; once every pile of the grid holds a card, the
/// starter joins every hand as a fifth card. Fifteens, pairs and runs count in a line of any
/// length; a flush needs a full line of at least four cards.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct CribbageRules {
    /// Group whose first pile's top card is the starter, read when the grid is full. Usually
    /// the waste: the card turned after the grid is filled. No starter if left out or empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starter: Option<String>,
    #[serde(default, skip_serializing_if = "CribbagePoints::is_standard")]
    pub points: CribbagePoints,
}

impl CribbageRules {
    /// Standard points, with the starter on top of `group`'s first pile.
    pub fn with_starter(group: &str) -> CribbageRules {
        CribbageRules {
            starter: Some(group.to_string()),
            points: CribbagePoints::default(),
        }
    }
}

impl Default for CribbageRules {
    /// Standard points, no starter.
    fn default() -> Self {
        CribbageRules {
            starter: None,
            points: CribbagePoints::default(),
        }
    }
}

/// Points for each cribbage combination. Defaults are the standard values.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
#[non_exhaustive]
pub struct CribbagePoints {
    /// Each different set of cards adding up to 15 (court cards count 10, aces 1).
    pub fifteen: u32,
    /// Each pair of cards of the same rank.
    pub pair: u32,
    /// Each card of each run of three or more ranks in sequence (ace low), counted once per
    /// different set of cards making the run.
    pub run_card: u32,
    /// A full line all of one suit.
    pub flush: u32,
    /// More when the starter is that suit too.
    pub flush_starter: u32,
    /// For each hand holding the jack of the starter's suit ("one for his nob").
    pub nobs: u32,
    /// Once, if the starter is a jack ("two for his heels").
    pub heels: u32,
}

impl Default for CribbagePoints {
    fn default() -> Self {
        CribbagePoints {
            fifteen: 2,
            pair: 2,
            run_card: 1,
            flush: 4,
            flush_starter: 1,
            nobs: 1,
            heels: 2,
        }
    }
}

impl CribbagePoints {
    pub fn is_standard(&self) -> bool {
        *self == CribbagePoints::default()
    }
}

/// Points for each poker hand: a named table or explicit points.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
#[non_exhaustive]
pub enum PokerTable {
    Named(PokerScoring),
    Points(PokerPoints),
}

impl PokerTable {
    pub fn points(&self) -> PokerPoints {
        match self {
            PokerTable::Named(PokerScoring::American) => PokerPoints {
                pair: 2,
                two_pair: 5,
                three: 10,
                straight: 15,
                flush: 20,
                full_house: 25,
                four: 50,
                straight_flush: 75,
                royal_flush: 100,
            },
            PokerTable::Named(PokerScoring::English) => PokerPoints {
                pair: 1,
                two_pair: 3,
                three: 6,
                straight: 12,
                flush: 5,
                full_house: 10,
                four: 16,
                straight_flush: 30,
                royal_flush: 30,
            },
            PokerTable::Points(p) => p.clone(),
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PokerScoring {
    /// Pair 2, two pair 5, three of a kind 10, straight 15, flush 20, full house 25, four of a
    /// kind 50, straight flush 75, royal flush 100.
    American,
    /// Pair 1, two pair 3, three of a kind 6, straight 12, flush 5, full house 10, four of a
    /// kind 16, straight or royal flush 30.
    English,
}

/// Points per poker hand. A hand counts as its highest-ranking combination (in the usual poker
/// order), whatever the points.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
#[non_exhaustive]
pub struct PokerPoints {
    pub pair: u32,
    pub two_pair: u32,
    pub three: u32,
    pub straight: u32,
    pub flush: u32,
    pub full_house: u32,
    pub four: u32,
    pub straight_flush: u32,
    pub royal_flush: u32,
}

/// A move that draws out the second card of a pile, leaving the top card where it is.
///
/// A pile of group `from` with at least two cards may send its second card to the first pile
/// that accepts it, trying the groups of `to` in order (piles in order within a group, never
/// the pile itself). Limit how often with [`AuxEvent::Extract`] gates and updates. Piles are
/// not symmetric, since which pile is first matters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ExtractSecond {
    pub from: String,
    pub to: Vec<String>,
}

impl ExtractSecond {
    pub fn new(from: &str, to: &[&str]) -> ExtractSecond {
        ExtractSecond {
            from: from.to_string(),
            to: to.iter().map(|s| s.to_string()).collect(),
        }
    }
}

/// Counter rules: two small signed counters kept with the position.
///
/// `updates` change a counter when an event happens (a stock deal, a move between two groups);
/// `gates` forbid an event unless a condition holds. Conditions are tested on the position
/// before the event. Counters are part of the position (hashed, and saved in position data).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct AuxRules {
    /// Starting values of the two counters.
    #[serde(default, skip_serializing_if = "is_zero_pair")]
    pub initial: [i16; 2],
    /// Counter changes, applied in order for every matching event.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub updates: Vec<AuxUpdate>,
    /// An event is allowed only if every gate for it holds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gates: Vec<AuxGate>,
}

fn is_zero_pair(p: &[i16; 2]) -> bool {
    *p == [0, 0]
}

impl AuxRules {
    /// No counters changes or gates yet, counters starting at `initial`.
    pub fn new(initial: [i16; 2]) -> AuxRules {
        AuxRules {
            initial,
            updates: Vec::new(),
            gates: Vec::new(),
        }
    }

    /// Change counter `slot` with `op` when `on` happens (and `when` holds, if given).
    pub fn update(mut self, on: AuxEvent, when: Option<AuxCond>, slot: u8, op: AuxOp) -> Self {
        self.updates.push(AuxUpdate { on, when, slot, op });
        self
    }

    /// Allow `on` only while `require` holds.
    pub fn gate(mut self, on: AuxEvent, require: AuxCond) -> Self {
        self.gates.push(AuxGate { on, require });
        self
    }
}

/// A counter change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct AuxUpdate {
    pub on: AuxEvent,
    /// Only when this holds (tested before the event). Default: always.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<AuxCond>,
    /// Which counter: 0 or 1.
    pub slot: u8,
    pub op: AuxOp,
}

/// A condition on an event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct AuxGate {
    pub on: AuxEvent,
    pub require: AuxCond,
}

/// Something that happens in play.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AuxEvent {
    /// The stock deals, or the waste is turned back into it, or the tableau is redealt. Test
    /// whether the stock is empty with a condition to tell the cases apart.
    Deal,
    /// A card (or run) moves from a pile of group `from` to a pile of group `to`; a group left
    /// out matches any. Cards that go by themselves (refills, settling) are not moves.
    Transfer {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<String>,
    },
    /// A pile of `group` (any group if left out) is about to be refilled automatically.
    /// Only usable in gates.
    Refill {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
    },
    /// The second card of a pile is drawn out ([`Rules::extract_second`]).
    Extract,
}

/// How a counter changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AuxOp {
    /// Set to a value.
    Set(i16),
    /// Raise to at least `floor` (if given), add `by`, then reduce modulo `modulo` (if given).
    Add {
        by: i16,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        modulo: Option<i16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        floor: Option<i16>,
    },
    /// Set to the index, within its group, of the pile the moved cards came from. A
    /// [`AuxEvent::Transfer`] only. Makes pile numbering matter, so piles are not symmetric.
    SourcePile,
}

/// A test on the position (and, for moves, the cards moved).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AuxCond {
    /// Counter `slot` compared with `value`.
    Counter {
        slot: u8,
        cmp: AuxCmp,
        value: i16,
    },
    /// Some pile of the group is empty.
    AnyEmpty {
        group: String,
    },
    /// Some pile of the group holds a card.
    AnyNonEmpty {
        group: String,
    },
    /// The first card moved has rank `counter + offset` (a [`AuxEvent::Transfer`] only).
    RankIsCounter {
        slot: u8,
        offset: i16,
    },
    /// The counter holds a pile index, and it and the pile the cards come from (an index in
    /// its own group) lie together in one of the `sets` (a [`AuxEvent::Transfer`] only).
    SharesSetWithSource {
        slot: u8,
        sets: Vec<Vec<u16>>,
    },
    Not(Box<AuxCond>),
    All(Vec<AuxCond>),
    Any(Vec<AuxCond>),
}

/// A comparison.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AuxCmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Rules {
    pub fn from_json(s: &str) -> Result<Rules, serde_json::Error> {
        serde_json::from_str(s)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("rules serialize")
    }

    /// Return a copy of these rules with `patch` applied using RFC 7396 JSON Merge Patch.
    ///
    /// Object fields are merged recursively; `null` removes a field (falling back to its default),
    /// and arrays or scalars replace the existing value.
    pub fn patch(&self, patch: &serde_json::Value) -> Result<Rules, serde_json::Error> {
        let mut base = serde_json::to_value(self)?;
        merge_json_value(&mut base, patch);
        serde_json::from_value(base)
    }

    /// Return a copy of these rules with a JSON Merge Patch string applied (e.g.
    /// `'{"stock":{"count":3}}'`).
    pub fn patch_json(&self, patch_json: &str) -> Result<Rules, serde_json::Error> {
        let patch: serde_json::Value = serde_json::from_str(patch_json)?;
        self.patch(&patch)
    }
}

fn merge_json_value(base: &mut serde_json::Value, patch: &serde_json::Value) {
    match (base, patch) {
        (serde_json::Value::Object(base_map), serde_json::Value::Object(patch_map)) => {
            for (k, v) in patch_map {
                if v.is_null() {
                    base_map.remove(k);
                } else if let Some(existing) = base_map.get_mut(k) {
                    merge_json_value(existing, v);
                } else {
                    base_map.insert(k.clone(), v.clone());
                }
            }
        }
        (base_slot, patch_val) => {
            *base_slot = patch_val.clone();
        }
    }
}

#[cfg(test)]
mod patch_tests {
    #[test]
    fn patch_json_modifies_preset_fields() {
        let kl1 = crate::presets::klondike1();
        let patched = kl1
            .patch_json(r#"{"stock":{"count":3,"unlimited_redeals":false,"redeals":2}}"#)
            .expect("patch should succeed");
        let st = patched.stock.as_ref().unwrap();
        assert_eq!(st.count, 3);
        assert!(!st.unlimited_redeals);
        assert_eq!(st.redeals, 2);
        // Unpatched fields remain intact.
        assert_eq!(patched.name, kl1.name);
        assert_eq!(patched.groups.len(), kl1.groups.len());
        assert!(crate::Game::new(patched).is_ok());
    }
}
