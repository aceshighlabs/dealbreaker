//! Condition expression DSL for rule gating hooks.

use serde::{Deserialize, Serialize};

/// Comparison operator used in [`Cond`] predicates.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// Pile or group target referenced by a [`Cond`] predicate.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Target {
    /// The pile currently being evaluated (destination for accept/empty, source for leave,
    /// target pile for flip/refill/compact).
    SelfPile,
    /// The pile immediately before `SelfPile` in the same group (`index - 1`).
    PrevPile,
    /// The pile immediately after `SelfPile` in the same group (`index + 1`).
    NextPile,
    /// The stock pile (if present).
    Stock,
    /// The waste pile (if present).
    Waste,
    /// The pile immediately to the left of the move's source pile in a grid group (`col > 0`).
    SourceLeft,
    /// The named group as a whole (aggregate card count).
    Group(String),
    /// Any pile in the named group (existential quantifier).
    AnyIn(String),
    /// Every pile in the named group (universal quantifier).
    AllIn(String),
    /// Pile `i % other.count` in the named group.
    SameIndex(String),
    /// Every pile of the `i`-th equal-sized slice in the named group.
    Slice(String),
    /// Specific 0-based pile index within a named group.
    Pile { group: String, pile: u16 },
}

/// A boolean condition evaluated against the game state and move/pile context.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Cond {
    /// Target pile(s) hold zero cards.
    Empty(Target),
    /// Target pile(s) hold at least one card.
    NonEmpty(Target),
    /// Target pile(s) are full (`min(max_cards, nranks)` or `max_cards`).
    Full(Target),
    /// Card count of `target` satisfies `count <cmp> n`.
    CardCount { target: Target, cmp: Cmp, n: usize },
    /// Maximum pile length across all piles of `group` satisfies `max_len <cmp> n`.
    MaxPileLen { group: String, cmp: Cmp, n: usize },
    /// Redeal / round counter (`redeals_used`) satisfies `redeals_used <cmp> n`.
    Round { cmp: Cmp, n: u32 },
    /// Number of cards remaining in the stock satisfies `stock_len <cmp> n`.
    StockCards { cmp: Cmp, n: usize },
    /// Auxiliary counter `slot` satisfies `aux[slot] <cmp> n`.
    Aux { slot: u8, cmp: Cmp, n: i16 },
    /// The rules' latch (`Rules::latch_group`) is currently set.
    Latch,
    /// The move's source pile matches `Target`.
    From(Target),
    /// The 0-based local index of `SelfPile` within its group satisfies `idx <cmp> n`.
    PileIndex { cmp: Cmp, n: usize },
    /// Logical negation.
    Not(Box<Cond>),
    /// Logical conjunction (all sub-conditions hold).
    All(Vec<Cond>),
    /// Logical disjunction (at least one sub-condition holds).
    Any(Vec<Cond>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmp_json_round_trip() {
        for cmp in [Cmp::Eq, Cmp::Ne, Cmp::Lt, Cmp::Le, Cmp::Gt, Cmp::Ge] {
            let json = serde_json::to_string(&cmp).unwrap();
            let back: Cmp = serde_json::from_str(&json).unwrap();
            assert_eq!(back, cmp);
        }
        assert_eq!(serde_json::to_string(&Cmp::Ge).unwrap(), r#""ge""#);
    }

    #[test]
    fn target_json_round_trip() {
        let targets = [
            Target::SelfPile,
            Target::PrevPile,
            Target::NextPile,
            Target::Stock,
            Target::Waste,
            Target::SourceLeft,
            Target::Group("tableau".into()),
            Target::AnyIn("reserve".into()),
            Target::AllIn("foundation".into()),
            Target::SameIndex("tableau".into()),
            Target::Slice("waste".into()),
            Target::Pile {
                group: "foundation".into(),
                pile: 2,
            },
        ];
        for t in &targets {
            let json = serde_json::to_string(t).unwrap();
            let back: Target = serde_json::from_str(&json).unwrap();
            assert_eq!(&back, t);
        }
        assert_eq!(
            serde_json::to_string(&Target::SelfPile).unwrap(),
            r#""self_pile""#
        );
        assert_eq!(
            serde_json::to_string(&Target::AllIn("foundation".into())).unwrap(),
            r#"{"all_in":"foundation"}"#
        );
    }

    #[test]
    fn cond_json_round_trip() {
        let cond = Cond::All(vec![
            Cond::Empty(Target::Stock),
            Cond::NonEmpty(Target::SameIndex("reserve".into())),
            Cond::Full(Target::Pile {
                group: "foundation".into(),
                pile: 0,
            }),
            Cond::CardCount {
                target: Target::Group("tableau".into()),
                cmp: Cmp::Ge,
                n: 12,
            },
            Cond::MaxPileLen {
                group: "reserve".into(),
                cmp: Cmp::Le,
                n: 2,
            },
            Cond::Round { cmp: Cmp::Eq, n: 0 },
            Cond::StockCards { cmp: Cmp::Lt, n: 5 },
            Cond::Aux {
                slot: 1,
                cmp: Cmp::Ne,
                n: -1,
            },
            Cond::Latch,
            Cond::From(Target::Waste),
            Cond::PileIndex { cmp: Cmp::Gt, n: 0 },
            Cond::Not(Box::new(Cond::Any(vec![
                Cond::Empty(Target::PrevPile),
                Cond::Empty(Target::NextPile),
                Cond::Empty(Target::SourceLeft),
                Cond::Empty(Target::Slice("sub".into())),
                Cond::Empty(Target::AnyIn("cells".into())),
            ]))),
        ]);
        let json = serde_json::to_string_pretty(&cond).unwrap();
        let back: Cond = serde_json::from_str(&json).unwrap();
        assert_eq!(back, cond);
    }
}
