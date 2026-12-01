//! Compiled intermediate representation (IR) for rule gating hooks and structural effects.
//!
//! [`Rules`](crate::rules::Rules) v2 condition hooks (`Cond`) and structural rule flags are
//! lowered at compile time into [`CompiledCond`], [`LeaveCheck`], [`PlaceCheck`], [`EmptyCheck`],
//! [`SettleEffect`], [`DealCheck`], and [`GlobalEffect`] values. Every group, pile index, and
//! special pile reference is resolved to numeric indices with zero string lookups at runtime, and
//! each IR item exposes [`EffectFlags`] summarizing its state dependencies and solver pruning
//! implications.

use std::ops::{BitOr, BitOrAssign};

use crate::rules::{Cmp, Cond, Frontier, PileKind, Rules, Target};

use super::{err_at, Group, RulesError, RulesErrorKind, State};

/// Bitflags summarizing side-effects and state dependencies of compiled IR predicates and rules.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct EffectFlags(pub u32);

impl EffectFlags {
    pub const EMPTY: Self = Self(0);
    pub const READS_EMPTY_PILES: Self = Self(1 << 0);
    pub const READS_PILE_INTERIOR: Self = Self(1 << 1);
    pub const BREAKS_GROUP_SYMMETRY: Self = Self(1 << 2);
    pub const AFFECTS_REDEAL_ORDER: Self = Self(1 << 3);
    pub const DISABLES_SAFE_AUTOPLAY: Self = Self(1 << 4);
    pub const DISABLES_TALON_COMPRESS: Self = Self(1 << 5);

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    #[cfg(test)]
    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOr for EffectFlags {
    type Output = Self;

    #[inline]
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for EffectFlags {
    #[inline]
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// Pile or group target resolved to numeric indices at compile time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CompiledTarget {
    SelfPile,
    PrevPile {
        group_start: u16,
    },
    NextPile {
        group_end: u16,
    },
    SourceLeft,
    Stock(Option<u16>),
    Waste(Option<u16>),
    Pile {
        group: u16,
        group_count: u16,
        pile: u16,
    },
    Group {
        group: u16,
        start: u16,
        count: u16,
    },
    AnyIn {
        group: u16,
        start: u16,
        count: u16,
    },
    AllIn {
        group: u16,
        start: u16,
        count: u16,
    },
    SameIndex {
        self_start: u16,
        ref_group: u16,
        ref_start: u16,
        ref_count: u16,
    },
    Slice {
        self_start: u16,
        ref_group: u16,
        ref_start: u16,
        slice_len: u16,
    },
}

impl CompiledTarget {
    #[inline]
    pub fn depends_on_from(&self) -> bool {
        matches!(self, Self::SourceLeft)
    }

    #[inline]
    pub fn breaks_symmetry(&self) -> bool {
        match self {
            Self::PrevPile { .. }
            | Self::NextPile { .. }
            | Self::SourceLeft
            | Self::SameIndex { .. }
            | Self::Slice { .. } => true,
            Self::Pile { group_count, .. } => *group_count > 1,
            Self::SelfPile
            | Self::Stock(_)
            | Self::Waste(_)
            | Self::Group { .. }
            | Self::AnyIn { .. }
            | Self::AllIn { .. } => false,
        }
    }

    #[inline]
    fn touches_group(&self, target_group: Option<u16>) -> bool {
        let Some(tg) = target_group else {
            return false;
        };
        match self {
            Self::Pile { group, .. }
            | Self::Group { group, .. }
            | Self::AnyIn { group, .. }
            | Self::AllIn { group, .. }
            | Self::SameIndex {
                ref_group: group, ..
            }
            | Self::Slice {
                ref_group: group, ..
            } => *group == tg,
            _ => false,
        }
    }

    #[inline]
    fn is_stock_or_waste(&self, stock_group: Option<u16>, waste_group: Option<u16>) -> bool {
        matches!(self, Self::Stock(_) | Self::Waste(_))
            || self.touches_group(stock_group)
            || self.touches_group(waste_group)
    }

    #[inline]
    fn is_only_group_pile(&self, target_group: u16) -> bool {
        match self {
            Self::Pile { group, .. }
            | Self::Group { group, .. }
            | Self::AnyIn { group, .. }
            | Self::AllIn { group, .. } => *group == target_group,
            _ => false,
        }
    }
}

/// Compiled boolean condition evaluated against [`State`] and pile/move context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CompiledCond {
    Empty(CompiledTarget),
    NonEmpty(CompiledTarget),
    Full(CompiledTarget),
    CardCount {
        target: CompiledTarget,
        cmp: Cmp,
        n: usize,
    },
    MaxPileLen {
        group: u16,
        start: u16,
        count: u16,
        cmp: Cmp,
        n: usize,
    },
    Round {
        cmp: Cmp,
        n: u32,
    },
    StockCards {
        stock_pile: Option<u16>,
        cmp: Cmp,
        n: usize,
    },
    Aux {
        slot: u8,
        cmp: Cmp,
        n: i16,
    },
    Latch,
    From(CompiledTarget),
    PileIndex {
        group_start: u16,
        cmp: Cmp,
        n: usize,
    },
    Not(Box<CompiledCond>),
    All(Vec<CompiledCond>),
    Any(Vec<CompiledCond>),
}

/// Context in which a [`CompiledCond`] is evaluated, used to derive precise [`EffectFlags`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum CondHook {
    Leave,
    Accept,
    EmptyAccept,
    Flip,
    Refill,
    Compact,
    Deal {
        target_group: u16,
        target_kind: PileKind,
    },
}

impl CompiledCond {
    /// Summarize the state dependencies and solver-pruning implications of this condition.
    #[cfg(test)]
    pub fn effects(
        &self,
        self_group: Option<u16>,
        stock_pile: Option<u16>,
        waste_pile: Option<u16>,
    ) -> EffectFlags {
        self.effects_inner(None, self_group, None, None, stock_pile, waste_pile, false)
    }

    pub(crate) fn effects_in(
        &self,
        hook: CondHook,
        self_group: u16,
        stock_group: Option<u16>,
        waste_group: Option<u16>,
        stock_pile: Option<u16>,
        waste_pile: Option<u16>,
    ) -> EffectFlags {
        self.effects_inner(
            Some(hook),
            Some(self_group),
            stock_group,
            waste_group,
            stock_pile,
            waste_pile,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn effects_inner(
        &self,
        hook: Option<CondHook>,
        self_group: Option<u16>,
        stock_group: Option<u16>,
        waste_group: Option<u16>,
        stock_pile: Option<u16>,
        waste_pile: Option<u16>,
        negated: bool,
    ) -> EffectFlags {
        let mut flags = EffectFlags::EMPTY;
        let touches_sw = |t: &CompiledTarget| -> bool {
            let sw_group = t.is_stock_or_waste(stock_group, waste_group);
            let sw_pile = match t {
                CompiledTarget::Stock(_) | CompiledTarget::Waste(_) => true,
                CompiledTarget::Pile { pile, .. } => {
                    stock_pile == Some(*pile) || waste_pile == Some(*pile)
                }
                _ => false,
            };
            sw_group || sw_pile
        };

        match self {
            Self::Empty(t) => {
                flags.insert(EffectFlags::READS_EMPTY_PILES);
                if t.breaks_symmetry() {
                    flags.insert(EffectFlags::BREAKS_GROUP_SYMMETRY);
                }
                let is_waste_deal_empty = matches!(
                    hook,
                    Some(CondHook::Deal {
                        target_group,
                        target_kind: PileKind::Waste,
                    }) if !negated
                        && (matches!(t, CompiledTarget::Waste(_))
                            || t.is_only_group_pile(target_group))
                );
                if touches_sw(t)
                    && ((!is_waste_deal_empty && self_group != stock_group) || hook.is_none())
                {
                    flags.insert(EffectFlags::DISABLES_TALON_COMPRESS);
                }

                let disables_autoplay = if negated {
                    true
                } else {
                    match hook {
                        Some(CondHook::Leave) => matches!(
                            t,
                            CompiledTarget::PrevPile { .. }
                                | CompiledTarget::NextPile { .. }
                                | CompiledTarget::SourceLeft
                                | CompiledTarget::Pile { .. }
                        ),
                        Some(CondHook::Accept | CondHook::EmptyAccept) => matches!(
                            t,
                            CompiledTarget::PrevPile { .. }
                                | CompiledTarget::NextPile { .. }
                                | CompiledTarget::SourceLeft
                                | CompiledTarget::SameIndex { .. }
                                | CompiledTarget::Slice { .. }
                                | CompiledTarget::Pile { .. }
                        ),
                        Some(CondHook::Flip) => {
                            !matches!(t, CompiledTarget::Stock(_) | CompiledTarget::Waste(_))
                        }
                        Some(CondHook::Refill | CondHook::Compact) => false,
                        Some(CondHook::Deal { .. }) => !is_waste_deal_empty,
                        None => matches!(
                            t,
                            CompiledTarget::PrevPile { .. }
                                | CompiledTarget::NextPile { .. }
                                | CompiledTarget::SourceLeft
                                | CompiledTarget::SameIndex { .. }
                                | CompiledTarget::Slice { .. }
                                | CompiledTarget::Pile { .. }
                        ),
                    }
                };
                if disables_autoplay {
                    flags.insert(EffectFlags::DISABLES_SAFE_AUTOPLAY);
                }
            }
            Self::NonEmpty(t) => {
                flags.insert(EffectFlags::READS_EMPTY_PILES);
                flags.insert(EffectFlags::DISABLES_SAFE_AUTOPLAY);
                if t.breaks_symmetry() {
                    flags.insert(EffectFlags::BREAKS_GROUP_SYMMETRY);
                }
                if touches_sw(t) && !matches!(hook, Some(CondHook::Deal { .. })) {
                    flags.insert(EffectFlags::DISABLES_TALON_COMPRESS);
                }
            }
            Self::Full(t) => {
                flags.insert(EffectFlags::READS_PILE_INTERIOR);
                flags.insert(EffectFlags::DISABLES_SAFE_AUTOPLAY);
                if t.breaks_symmetry() {
                    flags.insert(EffectFlags::BREAKS_GROUP_SYMMETRY);
                }
                if touches_sw(t) && !matches!(hook, Some(CondHook::Deal { .. })) {
                    flags.insert(EffectFlags::DISABLES_TALON_COMPRESS);
                }
            }
            Self::CardCount { target, .. } => {
                flags.insert(EffectFlags::READS_EMPTY_PILES);
                flags.insert(EffectFlags::READS_PILE_INTERIOR);
                flags.insert(EffectFlags::DISABLES_SAFE_AUTOPLAY);
                if target.breaks_symmetry() {
                    flags.insert(EffectFlags::BREAKS_GROUP_SYMMETRY);
                }
                if touches_sw(target) && !matches!(hook, Some(CondHook::Deal { .. })) {
                    flags.insert(EffectFlags::DISABLES_TALON_COMPRESS);
                }
            }
            Self::MaxPileLen { cmp, .. } => {
                flags.insert(EffectFlags::READS_PILE_INTERIOR);
                if negated || !matches!(cmp, Cmp::Le | Cmp::Lt) {
                    flags.insert(EffectFlags::DISABLES_SAFE_AUTOPLAY);
                }
            }
            Self::Round { .. } => {
                flags.insert(EffectFlags::DISABLES_SAFE_AUTOPLAY);
                flags.insert(EffectFlags::DISABLES_TALON_COMPRESS);
            }
            Self::StockCards { .. } => {
                flags.insert(EffectFlags::READS_EMPTY_PILES);
                flags.insert(EffectFlags::READS_PILE_INTERIOR);
                flags.insert(EffectFlags::DISABLES_SAFE_AUTOPLAY);
                flags.insert(EffectFlags::DISABLES_TALON_COMPRESS);
            }
            Self::Aux { .. } => {
                flags.insert(EffectFlags::DISABLES_SAFE_AUTOPLAY);
                flags.insert(EffectFlags::DISABLES_TALON_COMPRESS);
            }
            Self::Latch => {
                flags.insert(EffectFlags::READS_EMPTY_PILES);
                flags.insert(EffectFlags::DISABLES_SAFE_AUTOPLAY);
                flags.insert(EffectFlags::DISABLES_TALON_COMPRESS);
            }
            Self::From(t) => {
                if t.breaks_symmetry() {
                    flags.insert(EffectFlags::BREAKS_GROUP_SYMMETRY);
                }
            }
            Self::PileIndex { .. } => {
                flags.insert(EffectFlags::BREAKS_GROUP_SYMMETRY);
            }
            Self::Not(inner) => {
                flags |= inner.effects_inner(
                    hook,
                    self_group,
                    stock_group,
                    waste_group,
                    stock_pile,
                    waste_pile,
                    !negated,
                );
            }
            Self::All(items) | Self::Any(items) => {
                for item in items {
                    flags |= item.effects_inner(
                        hook,
                        self_group,
                        stock_group,
                        waste_group,
                        stock_pile,
                        waste_pile,
                        negated,
                    );
                }
            }
        }
        flags
    }

    pub fn depends_on_from(&self) -> bool {
        match self {
            Self::From(_) => true,
            Self::Empty(t)
            | Self::NonEmpty(t)
            | Self::Full(t)
            | Self::CardCount { target: t, .. } => t.depends_on_from(),
            Self::Not(inner) => inner.depends_on_from(),
            Self::All(items) | Self::Any(items) => items.iter().any(Self::depends_on_from),
            Self::MaxPileLen { .. }
            | Self::Round { .. }
            | Self::StockCards { .. }
            | Self::Aux { .. }
            | Self::Latch
            | Self::PileIndex { .. } => false,
        }
    }

    pub fn depends_on_self_pile(&self) -> bool {
        let target_depends = |t: &CompiledTarget| {
            matches!(
                t,
                CompiledTarget::SelfPile
                    | CompiledTarget::PrevPile { .. }
                    | CompiledTarget::NextPile { .. }
                    | CompiledTarget::SameIndex { .. }
                    | CompiledTarget::Slice { .. }
            )
        };
        match self {
            Self::Empty(t)
            | Self::NonEmpty(t)
            | Self::Full(t)
            | Self::CardCount { target: t, .. }
            | Self::From(t) => target_depends(t),
            Self::PileIndex { .. } => true,
            Self::Not(inner) => inner.depends_on_self_pile(),
            Self::All(items) | Self::Any(items) => items.iter().any(Self::depends_on_self_pile),
            Self::MaxPileLen { .. }
            | Self::Round { .. }
            | Self::StockCards { .. }
            | Self::Aux { .. }
            | Self::Latch => false,
        }
    }

    pub fn round_still_changes(&self, redeals_used: u32) -> bool {
        match self {
            Self::Round { cmp, n } => match cmp {
                Cmp::Eq | Cmp::Ne | Cmp::Le | Cmp::Gt => redeals_used <= *n,
                Cmp::Lt | Cmp::Ge => redeals_used < *n,
            },
            Self::Not(inner) => inner.round_still_changes(redeals_used),
            Self::All(items) | Self::Any(items) => {
                items.iter().any(|c| c.round_still_changes(redeals_used))
            }
            _ => false,
        }
    }

    pub fn mentions_empty_stock(&self, stock_group: Option<u16>) -> bool {
        match self {
            Self::Empty(t) => matches!(t, CompiledTarget::Stock(_)) || t.touches_group(stock_group),
            Self::Not(inner) => inner.mentions_empty_stock(stock_group),
            Self::All(items) | Self::Any(items) => {
                items.iter().any(|c| c.mentions_empty_stock(stock_group))
            }
            _ => false,
        }
    }

    pub fn mentions_empty_waste(&self, waste_group: Option<u16>) -> bool {
        match self {
            Self::Empty(t) => matches!(t, CompiledTarget::Waste(_)) || t.touches_group(waste_group),
            Self::Not(inner) => inner.mentions_empty_waste(waste_group),
            Self::All(items) | Self::Any(items) => {
                items.iter().any(|c| c.mentions_empty_waste(waste_group))
            }
            _ => false,
        }
    }

    pub fn is_only_target_empty(
        &self,
        target_group: u16,
        target_count: u16,
        is_waste: bool,
    ) -> bool {
        match self {
            Self::Empty(t) => match t {
                CompiledTarget::Waste(_) => is_waste,
                CompiledTarget::AllIn { group, .. } | CompiledTarget::Group { group, .. } => {
                    *group == target_group
                }
                CompiledTarget::Pile { group, .. } => *group == target_group && target_count == 1,
                _ => false,
            },
            Self::All(items) if !items.is_empty() => items
                .iter()
                .all(|c| c.is_only_target_empty(target_group, target_count, is_waste)),
            _ => false,
        }
    }

    pub(crate) fn collect_asymmetric_groups(&self, self_group: u16, asym: &mut [bool]) {
        let mut visit_target = |t: &CompiledTarget| match t {
            CompiledTarget::PrevPile { .. }
            | CompiledTarget::NextPile { .. }
            | CompiledTarget::SourceLeft => {
                asym[self_group as usize] = true;
            }
            CompiledTarget::SameIndex { ref_group, .. }
            | CompiledTarget::Slice { ref_group, .. } => {
                asym[self_group as usize] = true;
                asym[*ref_group as usize] = true;
            }
            CompiledTarget::Pile {
                group, group_count, ..
            } => {
                if *group_count > 1 {
                    asym[*group as usize] = true;
                }
            }
            CompiledTarget::SelfPile
            | CompiledTarget::Stock(_)
            | CompiledTarget::Waste(_)
            | CompiledTarget::Group { .. }
            | CompiledTarget::AnyIn { .. }
            | CompiledTarget::AllIn { .. } => {}
        };
        match self {
            Self::Empty(t)
            | Self::NonEmpty(t)
            | Self::Full(t)
            | Self::CardCount { target: t, .. }
            | Self::From(t) => visit_target(t),
            Self::PileIndex { .. } => {
                asym[self_group as usize] = true;
            }
            Self::Not(inner) => inner.collect_asymmetric_groups(self_group, asym),
            Self::All(items) | Self::Any(items) => {
                for item in items {
                    item.collect_asymmetric_groups(self_group, asym);
                }
            }
            Self::MaxPileLen { .. }
            | Self::Round { .. }
            | Self::StockCards { .. }
            | Self::Aux { .. }
            | Self::Latch => {}
        }
    }
}

/// Compiled leave gate for a group.
#[derive(Clone, Debug)]
pub(crate) enum LeaveCheck {
    Cond {
        cond: CompiledCond,
        self_group: u16,
        stock_group: Option<u16>,
        waste_group: Option<u16>,
        stock_pile: Option<u16>,
        waste_pile: Option<u16>,
    },
    MoveFromFrontier(Frontier),
    FreezeWhenBuilt,
    MoveFaceDownTop,
    ChooseBaseLock,
}

impl LeaveCheck {
    pub fn effects(&self) -> EffectFlags {
        match self {
            Self::Cond {
                cond,
                self_group,
                stock_group,
                waste_group,
                stock_pile,
                waste_pile,
            } => cond.effects_in(
                CondHook::Leave,
                *self_group,
                *stock_group,
                *waste_group,
                *stock_pile,
                *waste_pile,
            ),
            Self::MoveFromFrontier(_) => {
                EffectFlags::READS_EMPTY_PILES | EffectFlags::BREAKS_GROUP_SYMMETRY
            }
            Self::FreezeWhenBuilt => EffectFlags::READS_PILE_INTERIOR,
            Self::MoveFaceDownTop | Self::ChooseBaseLock => EffectFlags::EMPTY,
        }
    }
}

/// Compiled placement gate for a group.
#[derive(Clone, Debug)]
pub(crate) enum PlaceCheck {
    Cond {
        cond: CompiledCond,
        self_group: u16,
        stock_group: Option<u16>,
        waste_group: Option<u16>,
        stock_pile: Option<u16>,
        waste_pile: Option<u16>,
    },
    Reach,
    AcceptWholeFromGroup,
    RunMustFitBuild,
    FromPileMap {
        only_when_stock_non_empty: bool,
    },
    FromPileSets,
    OneWaySplit,
    FirstRoundBans,
    GridBottomOpen,
    RequireValidBase,
    NoBuildSingleWhileStock,
    AcceptAnyOnSingle,
    MatchDepthSuit,
    MatchLongestRank,
    RequiresRankOnPrev,
    MaxSameRank,
    SumLimit,
    Staging,
    TieredSet,
    AcceptOnFaceDown,
    LockBuildDir,
    LockPileDir,
    RepeatRank,
    RankSequence,
    UnrestrictedFrom,
    FinalFromSameIndex,
    ReplaceOnDrop,
    PushOffTo,
    SwapBases,
    SwapOnWasteMatch,
    WildPermissive,
    JokerAnywhere,
    JokerOnly,
    MinAcceptGt1,
}

impl PlaceCheck {
    pub fn effects(&self) -> EffectFlags {
        match self {
            Self::Cond {
                cond,
                self_group,
                stock_group,
                waste_group,
                stock_pile,
                waste_pile,
            } => cond.effects_in(
                CondHook::Accept,
                *self_group,
                *stock_group,
                *waste_group,
                *stock_pile,
                *waste_pile,
            ),
            Self::Reach | Self::OneWaySplit | Self::FromPileSets => {
                EffectFlags::BREAKS_GROUP_SYMMETRY
            }
            Self::FromPileMap {
                only_when_stock_non_empty,
            } => {
                let mut f =
                    EffectFlags::BREAKS_GROUP_SYMMETRY | EffectFlags::DISABLES_SAFE_AUTOPLAY;
                if *only_when_stock_non_empty {
                    f |= EffectFlags::READS_EMPTY_PILES | EffectFlags::DISABLES_TALON_COMPRESS;
                }
                f
            }
            Self::FirstRoundBans => {
                EffectFlags::BREAKS_GROUP_SYMMETRY | EffectFlags::DISABLES_TALON_COMPRESS
            }
            Self::FinalFromSameIndex => {
                EffectFlags::BREAKS_GROUP_SYMMETRY
                    | EffectFlags::READS_PILE_INTERIOR
                    | EffectFlags::DISABLES_SAFE_AUTOPLAY
            }
            Self::RequiresRankOnPrev => {
                EffectFlags::BREAKS_GROUP_SYMMETRY
                    | EffectFlags::READS_PILE_INTERIOR
                    | EffectFlags::DISABLES_SAFE_AUTOPLAY
            }
            Self::NoBuildSingleWhileStock => {
                EffectFlags::READS_EMPTY_PILES
                    | EffectFlags::READS_PILE_INTERIOR
                    | EffectFlags::DISABLES_SAFE_AUTOPLAY
                    | EffectFlags::DISABLES_TALON_COMPRESS
            }
            Self::SwapOnWasteMatch => {
                EffectFlags::BREAKS_GROUP_SYMMETRY
                    | EffectFlags::READS_PILE_INTERIOR
                    | EffectFlags::DISABLES_TALON_COMPRESS
            }
            Self::AcceptAnyOnSingle
            | Self::MatchDepthSuit
            | Self::MatchLongestRank
            | Self::SumLimit
            | Self::Staging
            | Self::TieredSet
            | Self::LockBuildDir
            | Self::LockPileDir
            | Self::RankSequence
            | Self::WildPermissive
            | Self::JokerAnywhere
            | Self::JokerOnly
            | Self::PushOffTo
            | Self::MinAcceptGt1 => {
                EffectFlags::READS_PILE_INTERIOR | EffectFlags::DISABLES_SAFE_AUTOPLAY
            }
            Self::UnrestrictedFrom => EffectFlags::DISABLES_SAFE_AUTOPLAY,
            Self::MaxSameRank
            | Self::RequireValidBase
            | Self::AcceptOnFaceDown
            | Self::RepeatRank
            | Self::AcceptWholeFromGroup
            | Self::RunMustFitBuild
            | Self::GridBottomOpen
            | Self::ReplaceOnDrop
            | Self::SwapBases => EffectFlags::READS_PILE_INTERIOR,
        }
    }
}

/// Compiled empty-pile acceptance gate for a group.
#[derive(Clone, Debug)]
pub(crate) enum EmptyCheck {
    Cond {
        cond: CompiledCond,
        self_group: u16,
        stock_group: Option<u16>,
        waste_group: Option<u16>,
        stock_pile: Option<u16>,
        waste_pile: Option<u16>,
    },
    AfterLeft,
    AfterNeighbor,
    AfterRing,
    AfterPile,
    AfterPileBottom,
    SameBase,
    UniqueSuits,
    UniqueRanks,
    CyclicRanks,
    SameSuitGroup,
    SameRankGroup,
    EmptyOpenAfterBases,
    EmptyOpenWhenFull,
    EmptyMatchSuitOf,
    StagedEmpty,
    EvenSegments,
}

impl EmptyCheck {
    pub fn effects(&self) -> EffectFlags {
        match self {
            Self::Cond {
                cond,
                self_group,
                stock_group,
                waste_group,
                stock_pile,
                waste_pile,
            } => cond.effects_in(
                CondHook::EmptyAccept,
                *self_group,
                *stock_group,
                *waste_group,
                *stock_pile,
                *waste_pile,
            ),
            Self::AfterLeft | Self::AfterNeighbor | Self::AfterRing | Self::AfterPile => {
                EffectFlags::BREAKS_GROUP_SYMMETRY
            }
            Self::AfterPileBottom => {
                EffectFlags::BREAKS_GROUP_SYMMETRY
                    | EffectFlags::READS_PILE_INTERIOR
                    | EffectFlags::DISABLES_SAFE_AUTOPLAY
            }
            Self::SameBase => EffectFlags::READS_PILE_INTERIOR,
            Self::UniqueSuits
            | Self::UniqueRanks
            | Self::CyclicRanks
            | Self::SameSuitGroup
            | Self::SameRankGroup => {
                EffectFlags::READS_PILE_INTERIOR | EffectFlags::DISABLES_SAFE_AUTOPLAY
            }
            Self::EmptyOpenAfterBases | Self::EmptyOpenWhenFull => {
                EffectFlags::BREAKS_GROUP_SYMMETRY | EffectFlags::READS_PILE_INTERIOR
            }
            Self::EmptyMatchSuitOf | Self::StagedEmpty | Self::EvenSegments => {
                EffectFlags::BREAKS_GROUP_SYMMETRY
                    | EffectFlags::READS_PILE_INTERIOR
                    | EffectFlags::DISABLES_SAFE_AUTOPLAY
            }
        }
    }
}

/// Compiled automatic post-move settle rule or condition.
#[derive(Clone, Debug)]
pub(crate) enum SettleEffect {
    FlipCond {
        cond: CompiledCond,
        self_group: u16,
        stock_group: Option<u16>,
        waste_group: Option<u16>,
        stock_pile: Option<u16>,
        waste_pile: Option<u16>,
    },
    RefillCond {
        cond: CompiledCond,
        self_group: u16,
        stock_group: Option<u16>,
        waste_group: Option<u16>,
        stock_pile: Option<u16>,
        waste_pile: Option<u16>,
    },
    CompactCond {
        cond: CompiledCond,
        self_group: u16,
        stock_group: Option<u16>,
        waste_group: Option<u16>,
        stock_pile: Option<u16>,
        waste_pile: Option<u16>,
    },
    Compact,
    CompactFaceUp,
    RefillFrom {
        positional: bool,
    },
    FaceDownWhileSameIndexNonEmpty,
    ClearWhenFull,
    ClearTops,
    AutoFoundationRank,
    SpillWhenHollow,
    FissionShift,
    FlushAtLen,
    PairFlush,
    Staging,
    TieredSet,
    StagedEmpty,
    RefillGroupOnLeave,
    RefillSelfOnLeave,
    JokerBomb,
    StockAuto,
}

impl SettleEffect {
    pub fn effects(&self) -> EffectFlags {
        match self {
            Self::FlipCond {
                cond,
                self_group,
                stock_group,
                waste_group,
                stock_pile,
                waste_pile,
            } => cond.effects_in(
                CondHook::Flip,
                *self_group,
                *stock_group,
                *waste_group,
                *stock_pile,
                *waste_pile,
            ),
            Self::RefillCond {
                cond,
                self_group,
                stock_group,
                waste_group,
                stock_pile,
                waste_pile,
            } => cond.effects_in(
                CondHook::Refill,
                *self_group,
                *stock_group,
                *waste_group,
                *stock_pile,
                *waste_pile,
            ),
            Self::CompactCond {
                cond,
                self_group,
                stock_group,
                waste_group,
                stock_pile,
                waste_pile,
            } => cond.effects_in(
                CondHook::Compact,
                *self_group,
                *stock_group,
                *waste_group,
                *stock_pile,
                *waste_pile,
            ),
            Self::Compact | Self::CompactFaceUp => {
                EffectFlags::READS_EMPTY_PILES | EffectFlags::BREAKS_GROUP_SYMMETRY
            }
            Self::RefillFrom { positional } => {
                let mut f = EffectFlags::READS_EMPTY_PILES;
                if *positional {
                    f |= EffectFlags::BREAKS_GROUP_SYMMETRY;
                }
                f
            }
            Self::FaceDownWhileSameIndexNonEmpty => {
                EffectFlags::READS_EMPTY_PILES
                    | EffectFlags::BREAKS_GROUP_SYMMETRY
                    | EffectFlags::DISABLES_SAFE_AUTOPLAY
            }
            Self::ClearWhenFull | Self::ClearTops => EffectFlags::READS_PILE_INTERIOR,
            Self::AutoFoundationRank => EffectFlags::EMPTY,
            Self::SpillWhenHollow => {
                EffectFlags::READS_EMPTY_PILES
                    | EffectFlags::READS_PILE_INTERIOR
                    | EffectFlags::BREAKS_GROUP_SYMMETRY
                    | EffectFlags::DISABLES_SAFE_AUTOPLAY
            }
            Self::FissionShift => {
                EffectFlags::READS_EMPTY_PILES
                    | EffectFlags::BREAKS_GROUP_SYMMETRY
                    | EffectFlags::DISABLES_SAFE_AUTOPLAY
            }
            Self::FlushAtLen
            | Self::PairFlush
            | Self::Staging
            | Self::TieredSet
            | Self::StagedEmpty => {
                EffectFlags::READS_PILE_INTERIOR | EffectFlags::DISABLES_SAFE_AUTOPLAY
            }
            Self::RefillGroupOnLeave | Self::RefillSelfOnLeave => {
                EffectFlags::READS_EMPTY_PILES | EffectFlags::DISABLES_SAFE_AUTOPLAY
            }
            Self::JokerBomb => {
                EffectFlags::AFFECTS_REDEAL_ORDER
                    | EffectFlags::DISABLES_SAFE_AUTOPLAY
                    | EffectFlags::DISABLES_TALON_COMPRESS
            }
            Self::StockAuto => EffectFlags::READS_EMPTY_PILES,
        }
    }
}

/// Compiled stock / redeal / secondary-stock rule or condition.
#[derive(Clone, Debug)]
pub(crate) enum DealCheck {
    Cond {
        cond: CompiledCond,
        stock_group: u16,
        target_group: u16,
        target_kind: PileKind,
        waste_group: Option<u16>,
        stock_pile: Option<u16>,
        waste_pile: Option<u16>,
    },
    SkipEmpty,
    FirstEmpty,
    DealEmptyFirst,
    SkipBuiltFrom,
    SkipRunWithRank,
    MaxDeals,
    OpenNextOnRank,
    FillGridHoles,
    RedealRedistributeReverse,
    SkipWhenSameIndexFull,
    DropToBeforeDeal,
    TopUpGroupTo,
    SweepToDiscardRound1,
    SweepGroupOnWaste,
    Bookend,
    RedealFromGroups,
    FillEmptyOrReshuffle,
    ReshuffleAtCounter,
    FanRows,
    WrapMidDeal,
    BonusRedeals,
    AutoForEmpty,
    RedealSwitchToAutoRefill,
    RedealBottomCountFrom,
    FaceUp,
    NonWasteRedeals,
    TableauRedeal,
    SecondaryStock,
}

impl DealCheck {
    pub fn effects(&self) -> EffectFlags {
        match self {
            Self::Cond {
                cond,
                stock_group,
                target_group,
                target_kind,
                waste_group,
                stock_pile,
                waste_pile,
            } => cond.effects_in(
                CondHook::Deal {
                    target_group: *target_group,
                    target_kind: *target_kind,
                },
                *stock_group,
                Some(*stock_group),
                *waste_group,
                *stock_pile,
                *waste_pile,
            ),
            Self::SkipEmpty | Self::FirstEmpty | Self::DealEmptyFirst | Self::AutoForEmpty => {
                EffectFlags::READS_EMPTY_PILES | EffectFlags::DISABLES_SAFE_AUTOPLAY
            }
            Self::SkipBuiltFrom | Self::SkipRunWithRank => {
                EffectFlags::READS_PILE_INTERIOR | EffectFlags::DISABLES_SAFE_AUTOPLAY
            }
            Self::MaxDeals => EffectFlags::DISABLES_SAFE_AUTOPLAY,
            Self::OpenNextOnRank
            | Self::FillGridHoles
            | Self::TopUpGroupTo
            | Self::SweepGroupOnWaste
            | Self::RedealSwitchToAutoRefill
            | Self::BonusRedeals => {
                EffectFlags::READS_EMPTY_PILES
                    | EffectFlags::AFFECTS_REDEAL_ORDER
                    | EffectFlags::DISABLES_SAFE_AUTOPLAY
                    | EffectFlags::DISABLES_TALON_COMPRESS
            }
            Self::RedealRedistributeReverse
            | Self::SkipWhenSameIndexFull
            | Self::DropToBeforeDeal
            | Self::SweepToDiscardRound1
            | Self::Bookend
            | Self::FillEmptyOrReshuffle
            | Self::ReshuffleAtCounter
            | Self::FanRows
            | Self::WrapMidDeal => {
                EffectFlags::READS_EMPTY_PILES
                    | EffectFlags::READS_PILE_INTERIOR
                    | EffectFlags::AFFECTS_REDEAL_ORDER
                    | EffectFlags::DISABLES_SAFE_AUTOPLAY
                    | EffectFlags::DISABLES_TALON_COMPRESS
            }
            Self::RedealFromGroups => {
                EffectFlags::AFFECTS_REDEAL_ORDER
                    | EffectFlags::DISABLES_SAFE_AUTOPLAY
                    | EffectFlags::DISABLES_TALON_COMPRESS
            }
            Self::RedealBottomCountFrom => {
                EffectFlags::READS_PILE_INTERIOR
                    | EffectFlags::AFFECTS_REDEAL_ORDER
                    | EffectFlags::DISABLES_TALON_COMPRESS
            }
            Self::FaceUp => EffectFlags::DISABLES_TALON_COMPRESS,
            Self::NonWasteRedeals | Self::TableauRedeal => {
                EffectFlags::AFFECTS_REDEAL_ORDER | EffectFlags::DISABLES_SAFE_AUTOPLAY
            }
            Self::SecondaryStock => {
                EffectFlags::READS_EMPTY_PILES
                    | EffectFlags::DISABLES_SAFE_AUTOPLAY
                    | EffectFlags::DISABLES_TALON_COMPRESS
            }
        }
    }
}

/// Global rule-level structural effects that restrict solver optimizations.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum GlobalEffect {
    SafeAutoplayDisabled,
    HasJokers,
    HasAux,
    HasRounds,
    HasExtractSecond,
    HasScore,
    TargetCardWin,
}

impl GlobalEffect {
    pub fn effects(self) -> EffectFlags {
        match self {
            Self::SafeAutoplayDisabled | Self::HasJokers | Self::TargetCardWin => {
                EffectFlags::DISABLES_SAFE_AUTOPLAY
            }
            Self::HasAux | Self::HasRounds | Self::HasExtractSecond => {
                EffectFlags::DISABLES_SAFE_AUTOPLAY | EffectFlags::DISABLES_TALON_COMPRESS
            }
            Self::HasScore => {
                EffectFlags::READS_PILE_INTERIOR | EffectFlags::DISABLES_SAFE_AUTOPLAY
            }
        }
    }
}

fn find_group_idx(rules: &Rules, name: &str, path: &str) -> Result<u16, RulesError> {
    rules
        .groups
        .iter()
        .position(|g| g.name == name)
        .map(|i| i as u16)
        .ok_or_else(|| {
            RulesError::at(
                path,
                RulesErrorKind::UnknownGroup,
                format!("no group named {name:?}"),
            )
        })
}

fn compile_target(
    target: &Target,
    rules: &Rules,
    groups: &[Group],
    self_gi: u16,
    stock_pile: Option<u16>,
    waste_pile: Option<u16>,
    path: &str,
) -> Result<CompiledTarget, RulesError> {
    let self_g = &groups[self_gi as usize];
    match target {
        Target::SelfPile => Ok(CompiledTarget::SelfPile),
        Target::PrevPile => Ok(CompiledTarget::PrevPile {
            group_start: self_g.start,
        }),
        Target::NextPile => Ok(CompiledTarget::NextPile {
            group_end: self_g.start + self_g.count,
        }),
        Target::SourceLeft => Ok(CompiledTarget::SourceLeft),
        Target::Stock => Ok(CompiledTarget::Stock(stock_pile)),
        Target::Waste => Ok(CompiledTarget::Waste(waste_pile)),
        Target::Group(name) => {
            let gi = find_group_idx(rules, name, &format!("{path}/group"))?;
            let g = &groups[gi as usize];
            Ok(CompiledTarget::Group {
                group: gi,
                start: g.start,
                count: g.count,
            })
        }
        Target::AnyIn(name) => {
            let gi = find_group_idx(rules, name, &format!("{path}/any_in"))?;
            let g = &groups[gi as usize];
            Ok(CompiledTarget::AnyIn {
                group: gi,
                start: g.start,
                count: g.count,
            })
        }
        Target::AllIn(name) => {
            let gi = find_group_idx(rules, name, &format!("{path}/all_in"))?;
            let g = &groups[gi as usize];
            Ok(CompiledTarget::AllIn {
                group: gi,
                start: g.start,
                count: g.count,
            })
        }
        Target::SameIndex(name) => {
            let ref_path = format!("{path}/same_index");
            let gi = find_group_idx(rules, name, &ref_path)?;
            let g = &groups[gi as usize];
            if g.count == 0 {
                return err_at(
                    ref_path,
                    RulesErrorKind::InvalidCount,
                    format!(
                        "{:?}: same_index group {:?} has no piles",
                        self_g.name, name
                    ),
                );
            }
            Ok(CompiledTarget::SameIndex {
                self_start: self_g.start,
                ref_group: gi,
                ref_start: g.start,
                ref_count: g.count,
            })
        }
        Target::Slice(name) => {
            let ref_path = format!("{path}/slice");
            let gi = find_group_idx(rules, name, &ref_path)?;
            let g = &groups[gi as usize];
            if self_g.count == 0 || g.count == 0 || g.count % self_g.count != 0 {
                return err_at(
                    ref_path,
                    RulesErrorKind::IncompatibleRules,
                    format!(
                        "{:?}: slice group {:?} pile count ({}) must be a nonzero multiple of {} ({})",
                        self_g.name, name, g.count, self_g.name, self_g.count
                    ),
                );
            }
            Ok(CompiledTarget::Slice {
                self_start: self_g.start,
                ref_group: gi,
                ref_start: g.start,
                slice_len: g.count / self_g.count,
            })
        }
        Target::Pile { group, pile } => {
            let gi = find_group_idx(rules, group, &format!("{path}/pile/group"))?;
            let g = &groups[gi as usize];
            if *pile >= g.count {
                return err_at(
                    format!("{path}/pile/pile"),
                    RulesErrorKind::InvalidValue,
                    format!(
                        "{:?}: condition names pile {pile} in {group:?}, which doesn't exist",
                        self_g.name
                    ),
                );
            }
            Ok(CompiledTarget::Pile {
                group: gi,
                group_count: g.count,
                pile: g.start + *pile,
            })
        }
    }
}

/// Maximum allowed nesting depth for a compiled [`Cond`] expression tree.
pub(crate) const MAX_COND_DEPTH: usize = 32;
/// Maximum allowed total AST nodes in a single compiled [`Cond`] expression tree.
pub(crate) const MAX_COND_NODES: usize = 512;

/// Compile a [`Cond`] expression into a [`CompiledCond`] with resolved indices.
pub(crate) fn compile_cond(
    cond: &Cond,
    rules: &Rules,
    groups: &[Group],
    self_gi: u16,
    stock_pile: Option<u16>,
    waste_pile: Option<u16>,
    path: &str,
) -> Result<CompiledCond, RulesError> {
    let mut nodes = 0usize;
    compile_cond_inner(
        cond, rules, groups, self_gi, stock_pile, waste_pile, path, 0, &mut nodes,
    )
}

#[allow(clippy::too_many_arguments)]
fn compile_cond_inner(
    cond: &Cond,
    rules: &Rules,
    groups: &[Group],
    self_gi: u16,
    stock_pile: Option<u16>,
    waste_pile: Option<u16>,
    path: &str,
    depth: usize,
    nodes: &mut usize,
) -> Result<CompiledCond, RulesError> {
    if depth > MAX_COND_DEPTH {
        return err_at(
            path,
            RulesErrorKind::CapacityExceeded,
            format!("condition nesting exceeds maximum depth {MAX_COND_DEPTH}"),
        );
    }
    *nodes += 1;
    if *nodes > MAX_COND_NODES {
        return err_at(
            path,
            RulesErrorKind::CapacityExceeded,
            format!("condition exceeds maximum node count {MAX_COND_NODES}"),
        );
    }
    match cond {
        Cond::Empty(t) => Ok(CompiledCond::Empty(compile_target(
            t,
            rules,
            groups,
            self_gi,
            stock_pile,
            waste_pile,
            &format!("{path}/empty"),
        )?)),
        Cond::NonEmpty(t) => Ok(CompiledCond::NonEmpty(compile_target(
            t,
            rules,
            groups,
            self_gi,
            stock_pile,
            waste_pile,
            &format!("{path}/non_empty"),
        )?)),
        Cond::Full(t) => Ok(CompiledCond::Full(compile_target(
            t,
            rules,
            groups,
            self_gi,
            stock_pile,
            waste_pile,
            &format!("{path}/full"),
        )?)),
        Cond::CardCount { target, cmp, n } => Ok(CompiledCond::CardCount {
            target: compile_target(
                target,
                rules,
                groups,
                self_gi,
                stock_pile,
                waste_pile,
                &format!("{path}/card_count/target"),
            )?,
            cmp: *cmp,
            n: *n,
        }),
        Cond::MaxPileLen { group, cmp, n } => {
            let gi = find_group_idx(rules, group, &format!("{path}/max_pile_len/group"))?;
            let g = &groups[gi as usize];
            Ok(CompiledCond::MaxPileLen {
                group: gi,
                start: g.start,
                count: g.count,
                cmp: *cmp,
                n: *n,
            })
        }
        Cond::Round { cmp, n } => Ok(CompiledCond::Round { cmp: *cmp, n: *n }),
        Cond::StockCards { cmp, n } => Ok(CompiledCond::StockCards {
            stock_pile,
            cmp: *cmp,
            n: *n,
        }),
        Cond::Aux { slot, cmp, n } => {
            if *slot >= 2 {
                return err_at(
                    format!("{path}/aux/slot"),
                    RulesErrorKind::InvalidValue,
                    format!("aux slot {slot} must be 0 or 1"),
                );
            }
            Ok(CompiledCond::Aux {
                slot: *slot,
                cmp: *cmp,
                n: *n,
            })
        }
        Cond::Latch => Ok(CompiledCond::Latch),
        Cond::From(t) => Ok(CompiledCond::From(compile_target(
            t,
            rules,
            groups,
            self_gi,
            stock_pile,
            waste_pile,
            &format!("{path}/from"),
        )?)),
        Cond::PileIndex { cmp, n } => Ok(CompiledCond::PileIndex {
            group_start: groups[self_gi as usize].start,
            cmp: *cmp,
            n: *n,
        }),
        Cond::Not(inner) => Ok(CompiledCond::Not(Box::new(compile_cond_inner(
            inner,
            rules,
            groups,
            self_gi,
            stock_pile,
            waste_pile,
            &format!("{path}/not"),
            depth + 1,
            nodes,
        )?))),
        Cond::All(items) => {
            let mut out = Vec::with_capacity(items.len());
            for (i, item) in items.iter().enumerate() {
                out.push(compile_cond_inner(
                    item,
                    rules,
                    groups,
                    self_gi,
                    stock_pile,
                    waste_pile,
                    &format!("{path}/all/{i}"),
                    depth + 1,
                    nodes,
                )?);
            }
            Ok(CompiledCond::All(out))
        }
        Cond::Any(items) => {
            let mut out = Vec::with_capacity(items.len());
            for (i, item) in items.iter().enumerate() {
                out.push(compile_cond_inner(
                    item,
                    rules,
                    groups,
                    self_gi,
                    stock_pile,
                    waste_pile,
                    &format!("{path}/any/{i}"),
                    depth + 1,
                    nodes,
                )?);
            }
            Ok(CompiledCond::Any(out))
        }
    }
}

#[inline]
fn cmp_ord<T: Ord>(cmp: Cmp, a: T, b: T) -> bool {
    match cmp {
        Cmp::Eq => a == b,
        Cmp::Ne => a != b,
        Cmp::Lt => a < b,
        Cmp::Le => a <= b,
        Cmp::Gt => a > b,
        Cmp::Ge => a >= b,
    }
}

#[inline]
fn resolve_source_left(from_pile: Option<u16>, game: &super::Game) -> Option<u16> {
    let from = from_pile?;
    let fg = game.group_of(from);
    let cols = fg.columns?;
    if cols == 0 {
        return None;
    }
    let local = from - fg.start;
    (local % cols > 0).then(|| from - 1)
}

#[inline]
pub(crate) fn is_pile_full(game: &super::Game, s: &State, p: u16) -> bool {
    let max_cards = game.rule(p).max_cards;
    let cap = if max_cards == u16::MAX {
        game.nranks as usize
    } else {
        max_cards as usize
    };
    s.piles[p as usize].len() >= cap
}

/// Evaluate a [`CompiledCond`] against `s`, `self_pile`, and optional `from_pile`.
pub(crate) fn eval_cond(
    cond: &CompiledCond,
    s: &State,
    self_pile: u16,
    from_pile: Option<u16>,
    game: &super::Game,
) -> bool {
    match cond {
        CompiledCond::Empty(target) => match target {
            CompiledTarget::SelfPile => s.piles[self_pile as usize].is_empty(),
            CompiledTarget::PrevPile { group_start } => {
                self_pile > *group_start && s.piles[self_pile as usize - 1].is_empty()
            }
            CompiledTarget::NextPile { group_end } => {
                self_pile + 1 < *group_end && s.piles[self_pile as usize + 1].is_empty()
            }
            CompiledTarget::SourceLeft => {
                resolve_source_left(from_pile, game).is_some_and(|p| s.piles[p as usize].is_empty())
            }
            CompiledTarget::Stock(sp) => sp.is_none_or(|p| s.piles[p as usize].is_empty()),
            CompiledTarget::Waste(wp) => wp.is_none_or(|p| s.piles[p as usize].is_empty()),
            CompiledTarget::Pile { pile, .. } => s.piles[*pile as usize].is_empty(),
            CompiledTarget::SameIndex {
                self_start,
                ref_start,
                ref_count,
                ..
            } => {
                let p = *ref_start + (self_pile - *self_start) % *ref_count;
                s.piles[p as usize].is_empty()
            }
            CompiledTarget::Group { start, count, .. }
            | CompiledTarget::AllIn { start, count, .. } => {
                (*start..*start + *count).all(|p| s.piles[p as usize].is_empty())
            }
            CompiledTarget::AnyIn { start, count, .. } => {
                (*start..*start + *count).any(|p| s.piles[p as usize].is_empty())
            }
            CompiledTarget::Slice {
                self_start,
                ref_start,
                slice_len,
                ..
            } => {
                let lo = *ref_start + (self_pile - *self_start) * *slice_len;
                (lo..lo + *slice_len).all(|p| s.piles[p as usize].is_empty())
            }
        },
        CompiledCond::NonEmpty(target) => match target {
            CompiledTarget::SelfPile => !s.piles[self_pile as usize].is_empty(),
            CompiledTarget::PrevPile { group_start } => {
                self_pile > *group_start && !s.piles[self_pile as usize - 1].is_empty()
            }
            CompiledTarget::NextPile { group_end } => {
                self_pile + 1 < *group_end && !s.piles[self_pile as usize + 1].is_empty()
            }
            CompiledTarget::SourceLeft => resolve_source_left(from_pile, game)
                .is_some_and(|p| !s.piles[p as usize].is_empty()),
            CompiledTarget::Stock(sp) => sp.is_some_and(|p| !s.piles[p as usize].is_empty()),
            CompiledTarget::Waste(wp) => wp.is_some_and(|p| !s.piles[p as usize].is_empty()),
            CompiledTarget::Pile { pile, .. } => !s.piles[*pile as usize].is_empty(),
            CompiledTarget::SameIndex {
                self_start,
                ref_start,
                ref_count,
                ..
            } => {
                let p = *ref_start + (self_pile - *self_start) % *ref_count;
                !s.piles[p as usize].is_empty()
            }
            CompiledTarget::Group { start, count, .. }
            | CompiledTarget::AnyIn { start, count, .. } => {
                (*start..*start + *count).any(|p| !s.piles[p as usize].is_empty())
            }
            CompiledTarget::AllIn { start, count, .. } => {
                (*start..*start + *count).all(|p| !s.piles[p as usize].is_empty())
            }
            CompiledTarget::Slice {
                self_start,
                ref_start,
                slice_len,
                ..
            } => {
                let lo = *ref_start + (self_pile - *self_start) * *slice_len;
                (lo..lo + *slice_len).all(|p| !s.piles[p as usize].is_empty())
            }
        },
        CompiledCond::Full(target) => match target {
            CompiledTarget::SelfPile => is_pile_full(game, s, self_pile),
            CompiledTarget::PrevPile { group_start } => {
                self_pile > *group_start && is_pile_full(game, s, self_pile - 1)
            }
            CompiledTarget::NextPile { group_end } => {
                self_pile + 1 < *group_end && is_pile_full(game, s, self_pile + 1)
            }
            CompiledTarget::SourceLeft => {
                resolve_source_left(from_pile, game).is_some_and(|p| is_pile_full(game, s, p))
            }
            CompiledTarget::Stock(sp) => sp.is_some_and(|p| is_pile_full(game, s, p)),
            CompiledTarget::Waste(wp) => wp.is_some_and(|p| is_pile_full(game, s, p)),
            CompiledTarget::Pile { pile, .. } => is_pile_full(game, s, *pile),
            CompiledTarget::SameIndex {
                self_start,
                ref_start,
                ref_count,
                ..
            } => {
                let p = *ref_start + (self_pile - *self_start) % *ref_count;
                is_pile_full(game, s, p)
            }
            CompiledTarget::Group { start, count, .. }
            | CompiledTarget::AllIn { start, count, .. } => {
                (*start..*start + *count).all(|p| is_pile_full(game, s, p))
            }
            CompiledTarget::AnyIn { start, count, .. } => {
                (*start..*start + *count).any(|p| is_pile_full(game, s, p))
            }
            CompiledTarget::Slice {
                self_start,
                ref_start,
                slice_len,
                ..
            } => {
                let lo = *ref_start + (self_pile - *self_start) * *slice_len;
                (lo..lo + *slice_len).all(|p| is_pile_full(game, s, p))
            }
        },
        CompiledCond::CardCount { target, cmp, n } => match target {
            CompiledTarget::SelfPile => cmp_ord(*cmp, s.piles[self_pile as usize].len(), *n),
            CompiledTarget::PrevPile { group_start } => {
                self_pile > *group_start && cmp_ord(*cmp, s.piles[self_pile as usize - 1].len(), *n)
            }
            CompiledTarget::NextPile { group_end } => {
                self_pile + 1 < *group_end
                    && cmp_ord(*cmp, s.piles[self_pile as usize + 1].len(), *n)
            }
            CompiledTarget::SourceLeft => resolve_source_left(from_pile, game)
                .is_some_and(|p| cmp_ord(*cmp, s.piles[p as usize].len(), *n)),
            CompiledTarget::Stock(sp) => {
                let len = sp.map_or(0, |p| s.piles[p as usize].len());
                cmp_ord(*cmp, len, *n)
            }
            CompiledTarget::Waste(wp) => {
                let len = wp.map_or(0, |p| s.piles[p as usize].len());
                cmp_ord(*cmp, len, *n)
            }
            CompiledTarget::Pile { pile, .. } => cmp_ord(*cmp, s.piles[*pile as usize].len(), *n),
            CompiledTarget::SameIndex {
                self_start,
                ref_start,
                ref_count,
                ..
            } => {
                let p = *ref_start + (self_pile - *self_start) % *ref_count;
                cmp_ord(*cmp, s.piles[p as usize].len(), *n)
            }
            CompiledTarget::Group { start, count, .. } => {
                let total: usize = (*start..*start + *count)
                    .map(|p| s.piles[p as usize].len())
                    .sum();
                cmp_ord(*cmp, total, *n)
            }
            CompiledTarget::AnyIn { start, count, .. } => {
                (*start..*start + *count).any(|p| cmp_ord(*cmp, s.piles[p as usize].len(), *n))
            }
            CompiledTarget::AllIn { start, count, .. } => {
                (*start..*start + *count).all(|p| cmp_ord(*cmp, s.piles[p as usize].len(), *n))
            }
            CompiledTarget::Slice {
                self_start,
                ref_start,
                slice_len,
                ..
            } => {
                let lo = *ref_start + (self_pile - *self_start) * *slice_len;
                (lo..lo + *slice_len).all(|p| cmp_ord(*cmp, s.piles[p as usize].len(), *n))
            }
        },
        CompiledCond::MaxPileLen {
            start,
            count,
            cmp,
            n,
            ..
        } => {
            let max_len = (*start..*start + *count)
                .map(|p| s.piles[p as usize].len())
                .max()
                .unwrap_or(0);
            cmp_ord(*cmp, max_len, *n)
        }
        CompiledCond::Round { cmp, n } => cmp_ord(*cmp, s.redeals_used, *n),
        CompiledCond::StockCards { stock_pile, cmp, n } => {
            stock_pile.is_some_and(|p| cmp_ord(*cmp, s.piles[p as usize].len(), *n))
        }
        CompiledCond::Aux { slot, cmp, n } => cmp_ord(*cmp, s.aux[*slot as usize], *n),
        CompiledCond::Latch => game.latch_group.is_some() && s.base_rank.is_some(),
        CompiledCond::From(target) => {
            let Some(from) = from_pile else {
                return false;
            };
            match target {
                CompiledTarget::SelfPile => from == self_pile,
                CompiledTarget::PrevPile { group_start } => {
                    self_pile > *group_start && from == self_pile - 1
                }
                CompiledTarget::NextPile { group_end } => {
                    self_pile + 1 < *group_end && from == self_pile + 1
                }
                CompiledTarget::SourceLeft => false,
                CompiledTarget::Stock(sp) => *sp == Some(from),
                CompiledTarget::Waste(wp) => *wp == Some(from),
                CompiledTarget::Pile { pile, .. } => from == *pile,
                CompiledTarget::SameIndex {
                    self_start,
                    ref_start,
                    ref_count,
                    ..
                } => from == *ref_start + (self_pile - *self_start) % *ref_count,
                CompiledTarget::Group { start, count, .. }
                | CompiledTarget::AnyIn { start, count, .. }
                | CompiledTarget::AllIn { start, count, .. } => {
                    (*start..*start + *count).contains(&from)
                }
                CompiledTarget::Slice {
                    self_start,
                    ref_start,
                    slice_len,
                    ..
                } => {
                    let lo = *ref_start + (self_pile - *self_start) * *slice_len;
                    (lo..lo + *slice_len).contains(&from)
                }
            }
        }
        CompiledCond::PileIndex {
            group_start,
            cmp,
            n,
        } => cmp_ord(*cmp, (self_pile - *group_start) as usize, *n),
        CompiledCond::Not(inner) => !eval_cond(inner, s, self_pile, from_pile, game),
        CompiledCond::All(items) => items
            .iter()
            .all(|c| eval_cond(c, s, self_pile, from_pile, game)),
        CompiledCond::Any(items) => items
            .iter()
            .any(|c| eval_cond(c, s, self_pile, from_pile, game)),
    }
}

/// Evaluate only `Round`, `Full`, and self `CardCount` gates for automatic foundation plays
/// (`auto_foundation_rank` / `divert_ranks`), bypassing unrelated conditions like `Empty(Stock)`.
pub(crate) fn eval_auto_foundation_cond(
    cond: &CompiledCond,
    s: &State,
    self_pile: u16,
    game: &super::Game,
) -> bool {
    match cond {
        CompiledCond::Round { .. }
        | CompiledCond::Full(_)
        | CompiledCond::CardCount {
            target: CompiledTarget::SelfPile,
            ..
        } => eval_cond(cond, s, self_pile, None, game),
        CompiledCond::All(items) => items
            .iter()
            .all(|c| eval_auto_foundation_cond(c, s, self_pile, game)),
        CompiledCond::Any(items) => items
            .iter()
            .any(|c| eval_auto_foundation_cond(c, s, self_pile, game)),
        CompiledCond::Not(inner) => match inner.as_ref() {
            CompiledCond::Round { .. }
            | CompiledCond::Full(_)
            | CompiledCond::CardCount {
                target: CompiledTarget::SelfPile,
                ..
            } => !eval_auto_foundation_cond(inner, s, self_pile, game),
            _ => true,
        },
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{BuildBy, Dir, EmptyRule, GroupRules, MoveUnit, Pack, PileKind, Rules};

    #[test]
    fn effect_flags_operations() {
        let mut f = EffectFlags::EMPTY;
        assert!(!f.contains(EffectFlags::READS_EMPTY_PILES));
        f.insert(EffectFlags::READS_EMPTY_PILES);
        assert!(f.contains(EffectFlags::READS_EMPTY_PILES));
        let u = f.union(EffectFlags::DISABLES_SAFE_AUTOPLAY);
        assert!(u.contains(EffectFlags::READS_EMPTY_PILES));
        assert!(u.contains(EffectFlags::DISABLES_SAFE_AUTOPLAY));
        let o = EffectFlags::BREAKS_GROUP_SYMMETRY | EffectFlags::AFFECTS_REDEAL_ORDER;
        let mut a = EffectFlags::EMPTY;
        a |= o;
        assert!(a.contains(EffectFlags::BREAKS_GROUP_SYMMETRY));
        assert!(a.contains(EffectFlags::AFFECTS_REDEAL_ORDER));
        assert!(!a.contains(EffectFlags::DISABLES_TALON_COMPRESS));
    }

    #[test]
    fn cond_evaluation_edge_cases() {
        use crate::card::{Card, Suit};
        use crate::rules::DealStep;
        let mut r = Rules::new(
            "ir_edge",
            Pack::new(&[Suit::Spades, Suit::Hearts], &[1, 2, 3]),
            vec![
                GroupRules::new("foundation", PileKind::Foundation, 2).max_cards(2),
                GroupRules::new("tableau", PileKind::Tableau, 4)
                    .layout(crate::rules::Layout::Grid { columns: 2 })
                    .build(BuildBy::Any, Dir::Any)
                    .empty(EmptyRule::Any)
                    .moves(MoveUnit::Top),
            ],
            vec![DealStep::to("tableau").rest()],
        );
        r.latch_group = Some("tableau".into());
        let g = super::super::Game::new(r).unwrap();
        let mut s = g.deal(0);
        // Set up piles: foundation[0] has 2 cards (full), tableau[0] has 1 card, tableau[1..3] empty.
        let f0 = g.groups[0].start;
        let t0 = g.groups[1].start;
        s.piles[f0 as usize] = vec![Card::new(Suit::Spades, 1), Card::new(Suit::Spades, 2)];
        s.piles[t0 as usize] = vec![Card::new(Suit::Hearts, 1)];
        s.aux = [3, -1];
        s.redeals_used = 1;

        let compile = |c: Cond, gi: u16| {
            compile_cond(&c, g.rules(), &g.groups, gi, g.stock_pile, g.waste, "/test").unwrap()
        };

        // Out-of-bounds PrevPile / NextPile / SourceLeft -> false for Empty, NonEmpty, Full, CardCount.
        for pred in [
            Cond::Empty(Target::PrevPile),
            Cond::NonEmpty(Target::PrevPile),
            Cond::Full(Target::PrevPile),
            Cond::CardCount {
                target: Target::PrevPile,
                cmp: Cmp::Eq,
                n: 0,
            },
        ] {
            let cc = compile(pred, 1);
            assert!(!eval_cond(&cc, &s, t0, None, &g));
        }
        for pred in [
            Cond::Empty(Target::NextPile),
            Cond::NonEmpty(Target::NextPile),
            Cond::Full(Target::NextPile),
            Cond::CardCount {
                target: Target::NextPile,
                cmp: Cmp::Eq,
                n: 0,
            },
        ] {
            let cc = compile(pred, 1);
            assert!(!eval_cond(&cc, &s, t0 + 3, None, &g));
        }
        // SourceLeft when from is col 0 (t0) or None -> false; when from is col 1 (t0+1) -> checks t0.
        let src_left_empty = compile(Cond::Empty(Target::SourceLeft), 1);
        let src_left_nonempty = compile(Cond::NonEmpty(Target::SourceLeft), 1);
        assert!(!eval_cond(&src_left_empty, &s, t0 + 2, None, &g));
        assert!(!eval_cond(&src_left_empty, &s, t0 + 2, Some(t0), &g));
        assert!(!eval_cond(&src_left_nonempty, &s, t0 + 2, Some(t0), &g));
        assert!(!eval_cond(&src_left_empty, &s, t0 + 2, Some(t0 + 1), &g));
        assert!(eval_cond(&src_left_nonempty, &s, t0 + 2, Some(t0 + 1), &g));

        // Absent Stock/Waste: Empty -> true, NonEmpty/Full -> false, CardCount -> 0, StockCards -> false.
        assert!(eval_cond(
            &compile(Cond::Empty(Target::Stock), 1),
            &s,
            t0,
            None,
            &g
        ));
        assert!(!eval_cond(
            &compile(Cond::NonEmpty(Target::Stock), 1),
            &s,
            t0,
            None,
            &g
        ));
        assert!(!eval_cond(
            &compile(Cond::Full(Target::Waste), 1),
            &s,
            t0,
            None,
            &g
        ));
        assert!(eval_cond(
            &compile(
                Cond::CardCount {
                    target: Target::Waste,
                    cmp: Cmp::Eq,
                    n: 0
                },
                1
            ),
            &s,
            t0,
            None,
            &g
        ));
        assert!(!eval_cond(
            &compile(Cond::StockCards { cmp: Cmp::Le, n: 5 }, 1),
            &s,
            t0,
            None,
            &g
        ));

        // SameIndex modulo wrapping: tableau[2] -> index 2 % 2 == 0 -> foundation[0] (full).
        assert!(eval_cond(
            &compile(Cond::Full(Target::SameIndex("foundation".into())), 1),
            &s,
            t0 + 2,
            None,
            &g
        ));
        assert!(!eval_cond(
            &compile(Cond::Full(Target::SameIndex("foundation".into())), 1),
            &s,
            t0 + 3,
            None,
            &g
        ));

        // PileIndex, Aux, Round, Latch, From.
        assert!(eval_cond(
            &compile(Cond::PileIndex { cmp: Cmp::Eq, n: 2 }, 1),
            &s,
            t0 + 2,
            None,
            &g
        ));
        assert!(eval_cond(
            &compile(
                Cond::Aux {
                    slot: 0,
                    cmp: Cmp::Eq,
                    n: 3
                },
                1
            ),
            &s,
            t0,
            None,
            &g
        ));
        assert!(eval_cond(
            &compile(Cond::Round { cmp: Cmp::Eq, n: 1 }, 1),
            &s,
            t0,
            None,
            &g
        ));
        assert!(!eval_cond(&compile(Cond::Latch, 1), &s, t0, None, &g));
        s.base_rank = Some(1);
        assert!(eval_cond(&compile(Cond::Latch, 1), &s, t0, None, &g));
        assert!(eval_cond(
            &compile(Cond::From(Target::SameIndex("foundation".into())), 1),
            &s,
            t0 + 2,
            Some(f0),
            &g
        ));
        assert!(!eval_cond(
            &compile(Cond::From(Target::SameIndex("foundation".into())), 1),
            &s,
            t0 + 2,
            None,
            &g
        ));

        // Verify CompiledCond::effects standalone derivation.
        let cc_prev = compile(Cond::Empty(Target::PrevPile), 1);
        let eff_prev = cc_prev.effects(Some(1), g.stock_pile, g.waste);
        assert!(eff_prev.contains(EffectFlags::READS_EMPTY_PILES));
        assert!(eff_prev.contains(EffectFlags::BREAKS_GROUP_SYMMETRY));
        assert!(eff_prev.contains(EffectFlags::DISABLES_SAFE_AUTOPLAY));

        let cc_stock = compile(Cond::Empty(Target::Stock), 1);
        let eff_stock = cc_stock.effects(Some(1), g.stock_pile, g.waste);
        assert!(eff_stock.contains(EffectFlags::READS_EMPTY_PILES));
        assert!(eff_stock.contains(EffectFlags::DISABLES_TALON_COMPRESS));
    }

    #[test]
    fn cond_depth_and_node_limits_are_enforced() {
        let g = crate::game::Game::new(crate::presets::klondike1()).unwrap();
        let compile = |cond: &Cond| {
            compile_cond(
                cond,
                &g.rules,
                &g.groups,
                3,
                g.stock_pile,
                g.waste,
                "/groups/3/can_accept_if",
            )
        };

        // Nesting of exactly MAX_COND_DEPTH (32 `Not` wrappers around a leaf) compiles cleanly.
        let mut ok_cond = Cond::Empty(Target::Stock);
        for _ in 0..MAX_COND_DEPTH {
            ok_cond = Cond::Not(Box::new(ok_cond));
        }
        assert!(compile(&ok_cond).is_ok());

        // One more level exceeds MAX_COND_DEPTH.
        let too_deep = Cond::Not(Box::new(ok_cond));
        let err = compile(&too_deep).unwrap_err();
        assert_eq!(err.kind, RulesErrorKind::CapacityExceeded);

        // Flat `All` with > MAX_COND_NODES leaves exceeds node cap without hitting depth cap.
        let too_wide = Cond::All(vec![Cond::Empty(Target::Stock); MAX_COND_NODES]);
        let err = compile(&too_wide).unwrap_err();
        assert_eq!(err.kind, RulesErrorKind::CapacityExceeded);
    }
}
