# Changelog

This project follows [Semantic Versioning](https://semver.org). Rule types, options and
results are `#[non_exhaustive]`, so new rule fields, rule kinds and options arrive in minor
releases. Build values with their constructors (`Rules::new`, `GroupRules::new`, `Build::new`,
`Pack::new`, `DealStep::to`, `StockRules::to`, …) or from JSON rather than struct literals, and
give `match`es on rule enums a wildcard arm. Changes to search heuristics or preset tuning may
change which solution is found and how fast, never a verdict ("unsolvable" stays a proof).

## 2.1.0

### Added

- **Core (`dealbreaker`):** Added Draw-1 stock relaxation unsolvability prover (`solve_with_relaxation`, `solve_with_relaxation_with_cancel`) and C++11 `std::mt19937` deal importer (`mt19937_deal`, `Mt19937`).
- **Core (`dealbreaker`):** Added `BeliefState` hidden-card tracking, info-gain tie-breaking, leak-proof visible-only heuristic fallback when PIMC hits budget, and fair-play evaluation runner (`play_fair`, `play_fair_with_cancel`, `FairPlayOptions`, `FairPlayPolicy`, `FairPlayResult`, `hint_with_belief`, `hints_with_belief`, `hint_with_belief_and_cancel`, `hints_with_belief_and_cancel`).
- **Core (`dealbreaker`):** Added IR-derived cyclic blocking-graph deadlock detector and stronger Theorem 4 forced foundation follow-up on partial-pile splits.
- **Demo:** Added smooth card-move animations with selectable playback speed and an `autoplay` URL flag.
- **Research & Docs:** Added solvability research & cross-verification documentation, 50-preset winnability & difficulty table, taxonomy atlas / rule-lattice sweep, and `mt19937` cross-verification and info-gap benchmark harnesses.

### Changed

- **Core (`dealbreaker`):** Improved solver pruning, heuristics, and solution shortening (suit-agnostic hashing, exact dead-end pruning, active-catcher `PilesBuilt` heuristic, tighter waste/redeal heuristics and fast-phase pruning, 0-move cycle removal and multi-step BFS bridging in `shorten`, and depth-bounded weighted-A* polish pass for long lines).
- **Core (`dealbreaker`):** Aligned cancellation APIs (`_with_cancel` / `_and_cancel`) and honored cancellation flags during solution shortening.
- **Project & Docs:** Updated GitHub and Pages URLs to `aceshighlabs`, regenerated hint-options schema and data-formats reference, and trimmed debuginfo in dev and release profiles.

### Fixed

- **Core (`dealbreaker`):** Tightened solver soundness guards, `BeliefState` shuffle tracking, bounded best-first verdict handling, `max_steps` cap enforcement after `safe_steps` in `play_fair`, and a `wasm32` unused `mut` warning in stock relaxation.

## 2.0.0

See the [v1 to v2 Migration Guide](docs/how-to/migrate-v2.md) for step-by-step upgrade instructions and the full legacy field mapping table.

### Breaking Changes

- **Core (`dealbreaker`):** Replaced 33 legacy one-off gating fields on `GroupRules` and `StockRules` with composable [`Cond`](docs/reference/rules-schema.md#cond) / `Target` / `Cmp` predicate hooks (`can_accept_if`, `can_empty_accept_if`, `can_leave_if`, `flip_if`, `refill_if`, `compact_if`, and `stock.can_deal_if`). `Rules::from_json` strictly parses v2 JSON with no implicit v1 fallback.
- **Core (`dealbreaker`):** Changed `RulesError` from a tuple struct `RulesError(pub String)` to a `#[non_exhaustive]` struct `{ path: String, kind: RulesErrorKind, message: String }` using RFC 6901 JSON Pointer paths (constructed via `RulesError::at`).
- **Core (`dealbreaker`):** Removed the no-op `json` Cargo feature flag (JSON serialization and deserialization are always enabled).
- **Core (`dealbreaker`, `schema` feature):** Upgraded `schemars` from `0.8` to `1.x` (`schema::*_schema()` now return `schemars::Schema` and emit JSON Schema Draft 2020-12).
- **Presets & Schemas:** Migrated built-in presets and checked-in JSON Schemas (`docs/schemas/*.schema.json`) to v2 `Cond` hooks and JSON Schema Draft 2020-12.

### Added

- **Core (`dealbreaker`):** Added `Cond`, `Target`, `Cmp`, `RulesErrorKind`, and `dealbreaker::rules::migrate::migrate_v1_json` for idempotent v1 → v2 JSON migration.
- **Core (`dealbreaker`):** Added compiled IR (`game/ir.rs`) with `EffectFlags` tracking state dependencies and soundness invariants across `Cond` predicates.
- **Core (`dealbreaker`):** Added cooperative clock hooks (`now_ms`) — `solver::{solve_with_clock, maximize_with_clock, last_winnable_with_clock}`, `hint::{hint_with_clock, hints_with_clock}`, and `grade::{grade_with_clock, find_deal_with_clock}` — to support `SolveOptions::timeout_ms` on targets without `std::time::Instant`.
- **Core (`dealbreaker`):** Added internal flat slab-backed `BoardArena` snapshots for low-allocation search and solution shortening.
- **Core (`dealbreaker`):** Added shared `protocol` DTOs (`SolveOut`, `BestOut`, `parse_opts_json`, `parse_cards_json`, `format_step_json`, `presets_json`) used consistently across CLI, WASM, C FFI, and Python.
- **CLI (`dealbreaker-cli`):** Added `dealbreaker migrate-rules <FILE> [--in-place]` (supporting `-` for stdin).
- **WASM / JS (`dealbreaker` npm):** Added `migrateRules(rules)` and `WorkerSolver.migrateRules(rules)`, cooperative `SolveOptions.timeout_ms` enforcement across all WebAssembly search endpoints (`solve`, `best`, `hint`, `hints`, `grade`, `findDeal`, `lastWinnable`) via `Date.now()`, and TypeScript definitions for `Cond`, `Target`, `Cmp`, `RulesError`, `RulesErrorKind`, `StateData.aux`, and `Step` (`pick`, `deal_secondary`, `extract`).
- **C ABI (`dealbreaker-ffi`):** Added `dealbreaker_migrate_rules` and `dealbreaker_format_step` to `dealbreaker.h`, plus ASan/UBSan sanitizer coverage in CI.
- **Python (`dealbreaker-py`):** Added `dealbreaker.migrate_rules(rules)` (backed by `migrate_rules_json`) and documented structured `RulesError` paths in `ValueError`.
- **Docs:** Added the v1 → v2 migration guide (`docs/how-to/migrate-v2.md`) and updated reference and architecture documentation.

### Changed

- **Core (`dealbreaker`):** Split monolithic `rules.rs`, `solver.rs`, `game/moves.rs`, and `game/play.rs` into focused module trees (`rules/{cond,deal,group,migrate,stock}`, `solver/{analysis,best_first,dfs,hash,heuristic,maximize,shorten}`, `game/moves/{generation,placement,removal}`, `game/play/{ops,settle,stock}`).
- **CLI (`dealbreaker-cli`):** Split `main.rs` into `args.rs` and `commands/{bench,grade,inspect,migrate,serve,solve}.rs`.
- **WASM / JS, C FFI, Python:** Adopted shared `dealbreaker::protocol` DTOs and helpers across bindings, eliminating duplicated JSON serialization and option-parsing logic.

### Fixed

- **Python (`dealbreaker-py`):** Hardened `run_interruptible` against panics and mutex poisoning while preserving GIL release, `CancelToken`, and `KeyboardInterrupt` handling.
- **C ABI (`dealbreaker-ffi`):** Hardened FFI error handling and string/handle lifetime checks, surfacing structured `RulesError` paths in `dealbreaker_last_error()`.

## 1.4.0

### App-Dev APIs, Bindings & Presets

- Added solitaire app-dev APIs across core, WebAssembly/JS, C FFI, Python, and CLI `serve`: `find_deal`, ranked `hints`, `autocomplete`, `describe_step`, `last_winnable`, and JSON rules patching.
- Added deal and game difficulty grading APIs and documentation.
- Added `AbortSignal` and timeout worker-respawn support to `WorkerSolver` in the JS/TS package.
- Added Ctrl-C interruption, native `.pyi` type stubs, and complete Python reference docs to `dealbreaker-py`.
- CLI `serve`: allowed omitting `steps` in `solve` responses and switched to buffered JSONL output.
- Expanded built-in presets to 50 games stored as compact JSON and skipped default fields during JSON serialization.

### Solver Performance & Search

- Added an adaptive beam search phase with stall detection, talon tie-breaking, and eager fast autoplay.
- Added sound dominance pruning (worry-back, run-split, and free draw-1 talon dominances) and prefiltered move generation (source-run face bitmask, stack-allocated active targets, and waste-accept talon prefiltering).
- Sped up state hashing and scoring with 8-byte incremental dirty-pile hashing, fast no-joker poker hand evaluation, compact counts, and incremental cribbage bounds.
- Improved heuristics for unbounded scored, row-win, gallery/parade, and non-foundation win rules; expanded benchmarks across all presets with parallel execution and baseline diffing.

### Rules Engine

- Expanded build and movement rules: `BuildBy::{SuitCycle, RankSuitColor, SuitChain, SuitOrSameRank}`, `Dir::{DownAny, DownOrSame, DoubleUp, Mirror}`, `Build::{gap_ranks, extra_pairs, extra_over, not_over, suit_steps}`, `MoveUnit::SuitSequence`, `SwapBases::Crossing`, and general counter/mode-switch state with event updates and gates.
- Expanded group, grid, and empty-pile rules: `EmptyRule::{SameBase, AfterRing}`, staged/chained/latch/dropdown/spill/compact opening and refill mechanics, repeating grid hole fill, push-off/fission/alignment mechanics, and permissive joker/wild rules.
- Expanded stock, deal, and redeal rules: `DealStep::{route, skip_ranks, alternate_colors, retry_after_divert, stop_when_out, split_after, set_aside}`, `RedealHow::{GridShuffleEndGaps, DealStaircase, ShuffleTopUp}`, `StockRules::{max_deals, skip_run_with_rank, auto_for_empty, final_also_to, redeal_gather_only, deal_down_then_up, drop_to_before_deal, fan_rows, reshuffle_at_counter, redeal_bottom_count_from, wrap_mid_deal, bonus_redeals}`, bookended deals, and talon buffers.
- Expanded removal, scoring, and win conditions: `RemovalKind::{SameRankIn, SameSuit, PairsSumOtherSuit, RankDistance}`, `WinRule::{PilesBuilt, CountAndEmpty, ColorSplit, EachRowScore, PilesEmpty, RingRuns, RoundScore, PackOrder, TargetCard}`, and multi-round cribbage play (`RoundRules`).

### Fixes & Hardening

- Hardened parsers, solver limits, web demo, and CI against untrusted inputs.
- Restored `--no-default-features` builds, preserved SemVer enum discriminant stability, saturated greedy score bounds, and fixed shared-rules links in the demo.
- Regenerated checked-in JSON Schemas and reference documentation.

## 1.3.0

### Bindings, Distribution & Documentation

- Added Python bindings (`crates/dealbreaker-py`, PyO3/maturin) with GIL release during search and automated PyPI wheel/sdist publishing.
- Added C ABI crate (`crates/dealbreaker-ffi`) with C header (`dealbreaker.h`), module map, XCFramework build script, and pre-built FFI release archives.
- Added multi-arch `FROM scratch` Docker image publishing to GHCR (`ghcr.io/aceshighlabs/dealbreaker`), `cargo-binstall` metadata, and static Linux `musl` CLI release binaries.
- Added VitePress documentation site with auto-generated reference pages and a live WebAssembly web demo deployed to GitHub Pages.
- Added optional `schema` feature (`schemars`) and checked-in JSON Schemas (`docs/schemas/*.schema.json`) for rules, states, steps, solve options, and hint options.

### Solver, Core & CLI

- Added optional `parallel` feature (`rayon`) for multi-threaded `hint()` Monte Carlo sampling and CLI `bench`.
- Allowed `"?"` / `"~?"` unknown face-down card placeholders in `hint()` positions (sampling only over the remaining unseen cards).
- Expanded CLI with `--version`, `validate`, `hint --json`, stdin (`-`) support for rules/positions, and strict rejection of unknown flags.
- Expanded rules model with:
  - Opening base-rank choice (`Rules::choose_base`), `Dir::UpAny`, `MoveUnit::AltColorRun` / `SameColorRun`, `EmptyRule::AfterNeighbor` / `AfterPile`, and `SwapBases`.
  - Group rules: `min_cards`, `empty_accepts_from`, `non_empty_max_accept`, `refill_count`, `refill_same_index`, `refill_nearest`, `refill_first_face_down`, `reach_both_ways`, `replace_on_drop`, `requires_prev_non_empty`, `max_same_rank`, `moves_when_stock_empty`, `moves_when_any_empty`, `moves_when_same_index_empty`, `flip_only_last`, `no_flip`, `final_from_same_index`, `lock_build_dir`, `lock_pile_dir`, `freeze_when_built`, `require_valid_base`, `supermove_complete_run`, `unrestricted_from`, `rank_sequence`, `unique_suits`, and `no_build_single_while_stock`.
  - Stock & redeal rules: `count_per_round`, `piles`, `piles_per_round`, `final_to`, `final_piles`, `final_split_to`, `deal_per_pile`, `deal_empty_first`, `divert_ranks`, `require_no_empty_group`, `redeal_reverse`, `redeal_shuffle`, `redeal_deal_all_alternating`, and `RedealHow::GridShuffleRandomGaps` / `RotateBottom` / `DealRows` / `RedistributePile` / `ShuffleRedeal`.
  - Deal, removal & win rules: `DealStep::{limit, one_per_suit, split_on_rank, auto_foundation, divert_ranks, drain_foundations}`, `RemovalKind::{ReachSuitOrRank, BetweenMatch, ContiguousSumMultiple}`, and `WinRule::{CountAndSpread, AllFull, RowsBuilt}`.
- `Build::gap_ranks` for stripped-pack rank adjacency.
- Fixed talon compression when waste/stock refills are active and hardened soundness invariants in rule compilation.

## 1.2.0

### JavaScript / TypeScript & Distribution

- Published typed `dealbreaker` npm package (`js/`) with ESM exports for browsers, bundlers, and Node.js (`>=18`), full TypeScript definitions (`Rules`, `StateData`, `Step`, `SolveOptions`, `SolveResult`, `MaxResult`, `Hint`), and `dealbreaker/worker` (`WorkerSolver`) for off-main-thread searches.
- Added `Solver.dealOrdered(cards)` and `Solver.validate(state)` to the WASM/JS API.
- Added automated release workflow (`.github/workflows/release.yml`) for crates.io, npm provenance publishing, and pre-built CLI binaries (Linux x86_64/arm64, macOS arm64/x86_64, Windows x86_64) with `SHA256SUMS.txt`.

### Solver & CLI

- Cooperative cancellation (`solve_with_cancel`, `maximize_with_cancel`, `hint_with_cancel`) via `&AtomicBool`, checked periodically in search loops and guaranteed never to report `Outcome::Unsolvable`.
- Wall-clock search timeouts via `SolveOptions::timeout_ms` / `SolveOptions::max_duration` (native targets) and CLI `--timeout-ms N`.
- Long-lived JSONL stdio server mode (`dealbreaker serve <GAME>`): compiles the game once and serves `deal`, `solve`, `best`, `hint`, `legal_steps`, `play_step`, `validate`, `is_won`, `score`, `rules`, and `quit` requests over `stdin`/`stdout`.

## 1.1.0

The first stable release.

### Games as data

- Rules model: pile groups with build rules (suit, colour, alternate, other suit, suit or rank,
  any; up, down, either, same, any; wrap, step, blocked ranks), empty-pile rules (including
  `dealt_base_offset`), move units (top card to FreeCell supermoves), capacities, per-pile
  overrides, overlapping layouts (pyramid, peaks, any covering graph) and grids.
- Stocks dealing to a waste, foundations or the tableau, with redeals; refills from reserves,
  the waste or the stock; tableau redeals (regroup, shuffle, Montana's grid shuffle, Monte
  Carlo's compaction).
- Removal games: pairs to a total, same-rank pairs, rank sets, lower of suit, optionally only
  between grid neighbours.
- Win conditions: all cards home, groups emptied, a count reached, piles left, rows in
  sequence, a score reached.
- Jokers as wild cards, in building, empty piles, runs, foundations (opt-in), removals and
  scored hands.
- Scoring: grid rows and columns as poker hands (American, English or custom points) or as
  cribbage hands with a starter.
- `Hooks` for one-off rules in Rust.
- 39 presets, from Klondike, FreeCell and Spider to Montana, Accordion, Poker Squares and
  Cribbage Squares.

### Solving

- Depth-first and best-first search with canonical 128-bit hashing, talon compression, safe
  autoplay and solution shortening. "Unsolvable" is a proof: only sound searches report it.
- `maximize` finds the highest score in scored games (limited discrepancy branch and bound).
- `hint` gives advice without looking at face-down cards.
- Search hints (`search` in the rules) tune the heuristic per game, as data; the hardest
  presets ship tuned.

### Interfaces

- Rust library (`dealbreaker`), with JSON for rules, positions and solutions.
- Command line (`dealbreaker-cli`, binary `dealbreaker`): list, rules, deal, solve, replay,
  hint, best, bench, with `--search` to try other heuristic weights.
- WebAssembly bindings for JavaScript and TypeScript.

### Testing

- Differential tests: small versions of every mechanic, solved by brute force and by every
  strategy, must agree exactly. Every solution is replayed through the checked API.
