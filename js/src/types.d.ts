export type Suit = "clubs" | "diamonds" | "hearts" | "spades";

export type Color = "red" | "black";

export type PileKind =
  | "tableau"
  | "foundation"
  | "cell"
  | "reserve"
  | "stock"
  | "waste";

export type Cmp = "eq" | "ne" | "lt" | "le" | "gt" | "ge";

export type Target =
  | "self_pile"
  | "prev_pile"
  | "next_pile"
  | "stock"
  | "waste"
  | "source_left"
  | { group: string }
  | { any_in: string }
  | { all_in: string }
  | { same_index: string }
  | { slice: string }
  | { pile: { group: string; pile: number } };

export type Cond =
  | { empty: Target }
  | { non_empty: Target }
  | { full: Target }
  | { card_count: { target: Target; cmp: Cmp; n: number } }
  | { max_pile_len: { group: string; cmp: Cmp; n: number } }
  | { round: { cmp: Cmp; n: number } }
  | { stock_cards: { cmp: Cmp; n: number } }
  | { aux: { slot: number; cmp: Cmp; n: number } }
  | "latch"
  | { from: Target }
  | { pile_index: { cmp: Cmp; n: number } }
  | { not: Cond }
  | { all: Cond[] }
  | { any: Cond[] };

export type RulesErrorKind =
  | "unknown_group"
  | "duplicate_group"
  | "invalid_count"
  | "incompatible_rules"
  | "capacity_exceeded"
  | "invalid_value";

export interface RulesError {
  path: string;
  kind: RulesErrorKind;
  message: string;
}

export type BuildBy =
  | "none"
  | "any"
  | "suit"
  | "alternate"
  | "same_color"
  | "other_suit"
  | "suit_or_rank"
  | "suit_or_same_rank"
  | "suit_cycle"
  | "rank_suit_color"
  | "suit_chain";

export type Dir =
  | "down"
  | "up"
  | "either"
  | "same"
  | "any"
  | "up_any"
  | "down_any"
  | "down_or_same"
  | "double_up"
  | "mirror";

export interface Build {
  by: BuildBy;
  dir?: Dir;
  wrap?: boolean;
  step?: number;
  suit_steps?: [Suit, number][];
  blocked_ranks?: number[];
  gap_ranks?: number[];
  extra_pairs?: [number, number][];
  extra_over?: [number, number][];
  not_over?: [number, number][];
  suit_cycle?: Suit[];
}

export type EmptyRule =
  | "none"
  | "any"
  | "dealt_base"
  | "same_base"
  | { rank: number }
  | { ranks: number[] }
  | { dealt_base_offset: number }
  | { after_left: { first: number } }
  | { after_neighbor: { first: number } }
  | { after_pile: { group: string; offset: number } }
  | { after_ring: { left_extra?: [number, number][] } }
  | { after_pile_bottom: { group: string; pile: number; offset: number } }
  | { except_ranks: number[] };

export type MoveUnit =
  | "none"
  | "top"
  | "run"
  | "suit_run"
  | "any_face_up"
  | "supermove"
  | "whole"
  | "top_or_whole"
  | "alt_color_run"
  | "same_color_run"
  | "suit_run_or_same_rank"
  | "suit_sequence"
  | "any_single";

export type Frontier = "last" | "first";
export type SwapBases = "both_single" | "either_pile" | "crossing";
export type Adjacency = "eight" | "four" | "same_line";

export type Layout =
  | "tri_peaks"
  | { pyramid: { rows: number } }
  | { covers: { covered_by: number[][] } }
  | { grid: { columns: number } }
  | { grid_vertical: { columns: number } }
  | { grid_bottom_open: { columns: number } };

export interface PileOverride {
  piles: number[];
  build?: Build;
  empty?: EmptyRule;
  moves?: MoveUnit;
  max_cards?: number;
  min_cards?: number;
  max_accept?: number;
  empty_max_accept?: number;
  non_empty_max_accept?: number;
  suit?: Suit;
  empty_suit?: Suit;
  color?: Color;
}

export interface FromPileMap {
  group: string;
  to: number[];
  only_when_stock_non_empty?: boolean;
  only_non_empty_dest?: boolean;
  except_ranks?: number[];
}

export interface ClearTops {
  to: string;
  sum: number;
}

export interface FirstRoundBan {
  to: number[];
  from_group: string;
  from: number[];
}

export interface SumLimit {
  target: number;
  values: number[];
  lift_ranks?: number[];
}

export interface FromPileSets {
  group: string;
  to: number[][];
}

export interface FlushAtLen {
  len: number;
  pull_from?: string;
  to: string;
}

export interface SecondaryStock {
  to: string;
  unlock_when_to_empty?: boolean;
  stay_unlocked_below?: number;
}

export interface LeaveRefill {
  group: string;
  reshuffle_from?: string;
}

export interface Staging {
  to: string;
  court_from: number;
  pip_sum: number;
  pip_courts?: number;
  court_set?: number[];
  distinct_ranks?: boolean;
  max_courts?: number;
  cap_pip_sum?: boolean;
  exact_at_pips?: number;
}

export interface PairFlush {
  bottom_ranks: number[];
  to: string;
  first?: number;
}

export interface TieredSet {
  to: string;
  bonus: number;
  joker_value: number;
}

export interface StagedEmpty {
  stride: number;
  source: string;
}

export interface GroupRules {
  name: string;
  kind: PileKind;
  count?: number;
  build?: Build;
  empty?: EmptyRule;
  moves?: MoveUnit;
  max_cards?: number;
  min_cards?: number;
  max_accept?: number;
  accepts_from?: string[];
  empty_accepts_from?: string[];
  refill_from?: string | string[];
  refill_count?: number;
  layout?: Layout;
  complete_runs?: boolean;
  reach?: number[];
  reach_both_ways?: boolean;
  reach_grid?: boolean;
  accept_whole_from_group?: boolean;
  run_must_fit_build?: boolean;
  move_runs_by?: Build[];
  repeat_rank?: number;
  dropdown?: boolean;
  from_pile_map?: FromPileMap;
  clear_tops?: ClearTops;
  first_round_bans?: FirstRoundBan[];
  row_start?: number;
  replace_on_drop?: string;
  compact?: boolean;
  suit?: Suit;
  exclude_suit?: Suit;
  empty_suit?: Suit;
  color?: Color;
  piles?: PileOverride[];
  wild?: boolean;
  requires_rank_on_prev?: boolean;
  match_longest_rank?: boolean;
  empty_max_accept?: number;
  compact_face_up?: boolean;
  refill_largest?: boolean;
  refill_on_empty?: boolean;
  max_same_rank?: number;
  move_from_frontier?: Frontier;
  empty_open_after_bases?: number;
  empty_open_when_full?: string;
  flip_only_last?: boolean;
  final_from_same_index?: string;
  lock_build_dir?: boolean;
  no_flip?: boolean;
  refill_same_index?: boolean;
  refill_nearest?: boolean;
  require_valid_base?: boolean;
  swap_bases?: SwapBases;
  swap_on_waste_match?: Adjacency;
  supermove_complete_run?: boolean;
  unrestricted_from?: string[];
  lock_pile_dir?: boolean;
  freeze_when_built?: boolean;
  accept_on_face_down?: boolean;
  one_way_split?: number;
  move_face_down_top?: boolean;
  rank_sequence?: number[];
  non_empty_max_accept?: number;
  unique_suits?: boolean;
  unique_ranks?: boolean;
  cyclic_ranks?: boolean;
  same_suit_group?: boolean;
  same_rank_group?: boolean;
  clear_when_full?: string;
  clear_same_rank?: boolean;
  auto_foundation_rank?: number;
  spill_when_hollow?: boolean;
  run_len?: number;
  no_build_single_while_stock?: boolean;
  refill_first_face_down?: boolean;
  face_down_while_same_index_non_empty?: string;
  accept_any_on_single?: boolean;
  empty_match_suit_of?: string;
  push_off_to?: string[];
  push_off_bypasses_accept?: boolean;
  fission_shift?: boolean;
  wild_permissive?: boolean;
  joker_anywhere?: boolean;
  joker_only?: boolean;
  no_jokers?: boolean;
  joker_bomb?: boolean;
  sum_limit?: SumLimit;
  refill_divert_ranks?: number[];
  min_accept?: number;
  from_pile_sets?: FromPileSets;
  flush_at_len?: FlushAtLen;
  match_depth_suit?: boolean;
  secondary_stock?: SecondaryStock;
  refill_group_on_leave?: LeaveRefill;
  refill_self_on_leave?: boolean;
  staging?: Staging;
  pair_flush?: PairFlush[];
  tiered_set?: TieredSet;
  staged_empty?: StagedEmpty;
  even_segments?: number;
  can_accept_if?: Cond;
  can_empty_accept_if?: Cond;
  can_leave_if?: Cond;
  flip_if?: Cond;
  refill_if?: Cond;
  compact_if?: Cond;
}

export interface Pack {
  copies?: number;
  suits?: Suit[];
  ranks?: number[];
  jokers?: number;
}

export interface BonusRedeals {
  groups: string[];
  threshold: number;
  max_redeals?: number;
}

export interface StockRules {
  to: string;
  count?: number;
  redeals?: number;
  unlimited_redeals?: boolean;
  auto?: boolean;
  first_empty?: boolean;
  skip_empty?: boolean;
  face_up?: boolean;
  count_per_round?: number[];
  final_to?: string;
  piles?: number[];
  final_piles?: number[];
  deal_per_pile?: boolean;
  drop_to_before_deal?: string;
  deal_down_then_up?: boolean;
  redeal_reverse?: boolean;
  redeal_flip_stock?: boolean;
  redeal_gather_only?: boolean;
  redeal_shuffle?: boolean;
  redeal_deal_all_alternating?: boolean;
  deal_empty_first?: boolean;
  divert_ranks?: number[];
  piles_per_round?: number[][];
  final_split_to?: string;
  final_also_to?: string;
  auto_for_empty?: string;
  skip_built_from?: number;
  max_deals?: number;
  skip_run_with_rank?: number;
  open_next_on_rank?: number;
  fill_grid_holes_then_row?: boolean;
  fill_grid_holes_repeat?: boolean;
  redeal_redistribute_reverse?: boolean;
  skip_when_same_index_full?: string;
  redeal_from_groups?: string[];
  redeal_waste_onto_group?: boolean;
  bookend?: string;
  top_up_group_to?: [string, number];
  redeal_switch_to_auto_refill?: string;
  sweep_to_discard_round1?: string;
  sweep_group_on_waste?: string;
  deal_after_play_to?: string;
  redeal_bottom_count_from?: string;
  fill_empty_or_reshuffle?: boolean;
  reshuffle_at_counter?: number;
  fan_rows?: string;
  wrap_mid_deal?: boolean;
  bonus_redeals?: BonusRedeals;
  can_deal_if?: Cond;
}

export type RedealHow =
  | "grid_shuffle"
  | "grid_shuffle_random_gaps"
  | "rotate_bottom"
  | "deal_rows"
  | "redistribute_pile"
  | "shuffle_redeal"
  | "grid_shuffle_end_gaps"
  | "deal_staircase"
  | { regroup: { per_pile: number } }
  | { shuffle: { per_pile: number } }
  | { compact: { refill_from?: string } }
  | { shuffle_top_up: { per_pile: number } }
  | { compact_columns: { refill_from?: string } }
  | { fill_empty: { refill_from: string } }
  | { shuffle_fill: { per_pile: number; reserve: string; divert_ranks?: number[] } };

export interface RedealRules {
  group: string;
  times?: number;
  unlimited?: boolean;
  how: RedealHow;
}

export interface AsideRule {
  ranks?: number[];
  rank_matches_pile?: boolean;
  count: number;
}

export interface SetAside {
  rules?: AsideRule[];
  per_round?: number;
}

export type DealRoute =
  | "suit"
  | { rank: { first_rank: number } }
  | { chain: { rank: number; to: string } }
  | { split: { rank: number; to: string } };

export interface DealStep {
  to: string;
  piles?: number[];
  count?: number;
  counts?: number[];
  rest?: boolean;
  ranks?: number[];
  limit?: number;
  face_up?: boolean;
  skip_ranks?: number[];
  kings_to_bottom?: boolean;
  alternate_colors?: boolean;
  retry_after_divert?: boolean;
  one_each?: boolean;
  collect?: number[];
  set_base?: boolean;
  of_base?: boolean;
  one_per_suit?: boolean;
  split_on_rank?: number;
  split_after?: boolean;
  auto_foundation?: boolean;
  divert_ranks?: number[];
  drain_foundations?: boolean;
  stop_when_out?: boolean;
  route?: DealRoute;
  set_aside?: SetAside;
}

export type RemovalKind =
  | "lower_of_suit"
  | "same_rank"
  | "same_suit"
  | { pairs_sum: { total: number; alone?: number[] } }
  | { rank_set: { ranks: number[] } }
  | { reach_suit_or_rank: { distances: number[] } }
  | { between_match: { max_len: number } }
  | { contiguous_sum_multiple: { divisor: number; max_len: number } }
  | { same_rank_in: { ranks: number[] } }
  | { rank_distance: { distances: number[] } }
  | { pairs_sum_other_suit: { total: number } }
  | { pairs_sum_same_suit: { total: number } };

export interface RemovalRules {
  kind: RemovalKind;
  from: string[];
  to: string;
  adjacent?: Adjacency;
  exclude_ranks?: number[];
  needs_latch?: boolean;
  min_len?: number;
  max_sum?: number;
  face_ten?: boolean;
}

export type PokerScoring = "american" | "english";

export interface PokerPoints {
  pair?: number;
  two_pair?: number;
  three?: number;
  straight?: number;
  flush?: number;
  full_house?: number;
  four?: number;
  straight_flush?: number;
  royal_flush?: number;
}

export type PokerTable = PokerScoring | PokerPoints;

export interface CribbagePoints {
  fifteen?: number;
  pair?: number;
  run_card?: number;
  flush?: number;
  flush_starter?: number;
  nobs?: number;
  heels?: number;
}

export interface CribbageRules {
  starter?: string;
  points?: CribbagePoints;
}

export type Hands = { poker: PokerTable } | { cribbage: CribbageRules };

export interface ScoreRules {
  group: string;
  hands: Hands;
}

export type WinRule =
  | "all_on_foundations"
  | { empty: string[] }
  | { piles_empty: { group: string; piles: number[]; empty: string[] } }
  | { count: { group: string; cards: number } }
  | { count_and_empty: { group: string; cards: number; empty: string[] } }
  | { count_and_spread: { group: string; cards: number; spread: string } }
  | { at_most_piles: { group: string; piles: number } }
  | { rows: { group: string; length?: number } }
  | { score: { at_least: number } }
  | { round_score: { at_least: number } }
  | { all_full: { group: string } }
  | { each_row_score: { at_least: number } }
  | { color_split: { group: string; red: number } }
  | { rows_built: { group: string; length?: number; build: Build } }
  | { pack_order: { group: string } }
  | {
      piles_built: {
        group: string;
        length?: number;
        build?: Build;
        empty?: string[];
        non_empty?: boolean;
        pile?: number;
        bottom?: number;
      };
    }
  | { ring_runs: { group: string; runs: number; length: number } }
  | { all_isolated: { group: string; empty?: string[] } }
  | { target_card: { group: string; discard: string; cards: number; exclude_piles?: number } };

export interface CardRef {
  suit: Suit;
  rank: number;
}

export interface ChooseBase {
  from: string;
  refill_from_stock?: boolean;
  deal_waste?: boolean;
  free_moves?: boolean;
  also_from?: string;
  lock_until_base?: string[];
}

export interface SearchHints {
  progress_weight?: number;
  down_weight?: number;
  disorder_weight?: number;
  blocker_weight?: number;
  cell_weight?: number;
  stock_weight?: number;
  fast_share?: number;
}

export interface ExtractSecond {
  from: string;
  to: string[];
}

export type AuxCmp = Cmp;

export type AuxEvent =
  | "deal"
  | { transfer: { from?: string; to?: string } }
  | { refill: { group?: string } }
  | "extract";

export type AuxOp =
  | { set: number }
  | { add: { by: number; modulo?: number; floor?: number } }
  | "source_pile";

export type AuxCond =
  | { counter: { slot: number; cmp: AuxCmp; value: number } }
  | { any_empty: { group: string } }
  | { any_non_empty: { group: string } }
  | { rank_is_counter: { slot: number; offset: number } }
  | { shares_set_with_source: { slot: number; sets: number[][] } }
  | { not: AuxCond }
  | { all: AuxCond[] }
  | { any: AuxCond[] };

export interface AuxUpdate {
  on: AuxEvent;
  when?: AuxCond;
  slot: number;
  op: AuxOp;
}

export interface AuxGate {
  on: AuxEvent;
  require: AuxCond;
}

export interface AuxRules {
  initial?: [number, number];
  updates?: AuxUpdate[];
  gates?: AuxGate[];
}

export interface RoundRules {
  crib: string;
  hands: string[];
  starter: string;
  discard: string;
  crib_down?: number;
  hand_size?: number;
  keep?: number;
  next_hand_after?: number;
  points?: CribbagePoints;
}

export interface Rules {
  $schema?: string;
  name: string;
  pack?: Pack;
  groups: GroupRules[];
  stock?: StockRules;
  redeal?: RedealRules;
  deal?: DealStep[];
  removal?: RemovalRules | RemovalRules[];
  score?: ScoreRules;
  win?: WinRule;
  auto_flip?: boolean;
  safe_autoplay?: boolean;
  search?: SearchHints;
  choose_base?: ChooseBase;
  latch_group?: string;
  deck_first?: CardRef[];
  separate_decks?: boolean;
  deck_last?: CardRef[];
  deck_last_rank?: number;
  aux?: AuxRules;
  extract_second?: ExtractSecond;
  rounds?: RoundRules;
}

/**
 * A position keyed by group name. Cards are bottom-first, e.g. `"AS"`, `"10H"`, `"~KC"` (face down),
 * or `"JK"` / `"~JK"` (joker). In `hint()`, unknown face-down cards may be written as `"?"` or `"~?"`.
 */
export interface StateData {
  piles: Record<string, string[][]>;
  redeals_used?: number;
  base_rank?: number;
  seed?: number;
  aux?: [number, number];
}

export interface PileRef {
  group: string;
  index: number;
}

export type Step =
  | { type: "deal" }
  | { type: "redeal" }
  | { type: "move"; from: PileRef; to: PileRef; count: number }
  | { type: "remove"; piles: PileRef[] }
  | { type: "pick"; from: PileRef; to: PileRef; index: number }
  | { type: "deal_secondary"; from: PileRef; to: PileRef }
  | { type: "extract"; from: PileRef; to: PileRef };

export type Strategy = "auto" | "depth_first" | "best_first";

export interface SolveOptions {
  strategy?: Strategy;
  max_states?: number;
  /** Wall-clock timeout in milliseconds for `solve()` and `best()`. */
  timeout_ms?: number;
  autoplay?: boolean;
  shorten?: boolean;
}

export type OutcomeLabel = "solved" | "unsolvable" | "gave-up";

export interface SolveResult {
  outcome: OutcomeLabel;
  states: number;
  steps?: Step[];
}

export interface MaxResult {
  score: number;
  proven: boolean;
  states: number;
  steps: Step[];
}

export interface HintOptions {
  samples?: number;
  solve?: SolveOptions;
  seed?: number;
  /** Maximum ranked candidates returned by `hints()` (default 3). */
  max_candidates?: number;
}

export interface Hint {
  step: Step;
  wins: number;
  samples: number;
  score?: number;
}

export interface HintReport {
  candidates: Hint[];
  samples: number;
  solved_samples: number;
  unsolvable_samples: number;
  gave_up_samples: number;
}

export type Difficulty = "easy" | "medium" | "hard";

export interface DifficultyCutoffs {
  easy_max: number;
  medium_max: number;
}

export interface GradeOptions {
  solve?: SolveOptions;
  playouts?: number;
  seed?: number;
  cutoffs?: DifficultyCutoffs;
}

export type DealGrade =
  | {
      status: "solvable";
      difficulty: Difficulty;
      score: number;
      playout_win_rate?: number;
      playout_wins: number;
      playouts: number;
      states: number;
      steps: number;
    }
  | { status: "unsolvable"; states: number }
  | { status: "unknown"; states: number };

export interface FindDealOptions {
  start_seed?: number;
  max_attempts?: number;
  difficulty?: Difficulty;
  grade?: GradeOptions;
  compute_grade?: boolean;
  include_solution?: boolean;
}

export interface FoundDeal {
  seed: number;
  state: StateData;
  attempts: number;
  grade?: DealGrade;
  steps?: Step[];
}

export interface AutoComplete {
  completes_game: boolean;
  steps: Step[];
}

export interface FlippedCard {
  pile: PileRef;
  card: string;
}

export interface StepDetails {
  step: Step;
  cards?: string[];
  onto?: string;
  flipped?: FlippedCard[];
  text: string;
}

export interface DescribeStepResult {
  details: StepDetails;
  state: StateData;
}

export interface LastWinnable {
  index?: number;
  undo_steps?: number;
  states: number;
}

export interface WorkerCallOptions {
  signal?: AbortSignal;
  timeoutMs?: number;
}

export interface PresetInfo {
  id: string;
  name: string;
}

export type InitInput =
  | RequestInfo
  | URL
  | Response
  | BufferSource
  | WebAssembly.Module;
