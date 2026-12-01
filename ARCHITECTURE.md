# Dealbreaker Architecture & Contributor Guide

Dealbreaker is a data-driven solitaire (patience) solver: every game is described as serializable JSON (`Rules`), compiled into compact lookup tables and IR predicates (`Game`), and solved by a single generic search engine (`solver`).

---

## Repository Layout

| Path | Role |
|---|---|
| `crates/dealbreaker` | Core Rust library: rules schema, compiler, IR, move engine, reversible play, search, hints, grading, scoring, 50 JSON presets, and shared `protocol` DTOs. Zero `unsafe`. |
| `crates/dealbreaker-cli` | `dealbreaker` CLI binary (`solve`, `best`, `hint`, `grade`, `bench`, `inspect`, `migrate-rules`, `serve` JSONL server). |
| `crates/dealbreaker-wasm` + `js/` | WebAssembly bindings (`wasm-bindgen`) and typed ESM/TypeScript npm package (`dealbreaker`, `dealbreaker/worker`). |
| `crates/dealbreaker-ffi` | Minimal C ABI (`dealbreaker.h`, `module.modulemap`), panic-safe `extern "C"` entry points with thread-local `dealbreaker_last_error()`. The only crate in the repo containing `unsafe`. |
| `crates/dealbreaker-py` | Python PyO3/maturin extension (`abi3-py310`), excluded from the root Cargo workspace because of Python linking; GIL-releasing and `Ctrl-C`-interruptible. |
| `fuzz/` | Standalone `cargo-fuzz` (libFuzzer) crate for untrusted JSON inputs (`rules_and_state`, `migrate_rules`). |
| `docs/` | VitePress documentation site, JSON Schemas (`docs/schemas/`), and reference-doc generators (`docs/scripts/`). |

---

## Core Engine Pipeline (`crates/dealbreaker/src/`)

```text
Rules JSON ──► rules/ (serde AST + Cond DSL + v1→v2 migrator)
                  │
                  ▼
               game/compile/ (validation, RFC 6901 RulesError, lookup tables, IR lowering)
                  │
                  ▼
               game/ir.rs (CompiledCond, Leave/Place/Empty checks, SettleEffect, EffectFlags)
                  │
                  ├──► game/moves/ (movable, placement, active-target generation, removals)
                  ├──► game/play/  (reversible Op journal, settle cascades, stock/redeal/rounds)
                  ├──► score.rs    (poker & cribbage hand evaluation + optimistic upper bounds)
                  └──► solver/     (DFS, best-first/beam + BoardArena, maximize, hash, heuristic, shorten)
                         │
                         ├──► hint.rs  (fair Monte Carlo hints without peeking at face-down cards)
                         └──► grade.rs (solvability & difficulty grading, find_deal)
```

### Key Submodules
- **`rules/{mod,cond,deal,group,migrate,stock}.rs`** — Public `#[non_exhaustive]` rule structs/enums, the `Cond`/`Target`/`Cmp` gating DSL, and idempotent v1 → v2 JSON migration (`migrate_v1_json`).
- **`game/compile/{mod,groups,stock,win,tables,tests}.rs`** — Validates rules with structured `RulesError { path, kind, message }`, compiles 52×52 bitmask `fits` tables, lowers `Cond` hooks (enforcing `MAX_COND_DEPTH = 32` and `MAX_COND_NODES = 512`), derives `EffectFlags`, and builds symmetry classes and move-gen tables.
- **`game/moves/{mod,placement,generation,removal}.rs`** — Legal move checks and generation. `gen_actions_with_empty` pre-filters active destinations on the stack; `gen_actions_unpruned` is used by `is_legal()` / player move validation.
- **`game/play/{mod,ops,settle,stock/{mod,deal,redeal,rounds}}.rs`** — Mutates `State` in place via primitive invertible `Op`s recorded into a journal so DFS explores branches with zero board clones.
- **`solver/{mod,dfs,best_first,maximize,hash,heuristic,analysis,shorten}.rs`** — Search strategies, incremental 128-bit canonical hashing, `BoardArena` contiguous snapshot storage, dominance pruning, talon compression, safe autoplay, and solution shortening.
- **`protocol.rs`** — Shared JSON DTOs (`SolveOut`, `BestOut`, option/card parsers, `format_step_json`, `presets_json`) consumed by CLI, WASM, FFI, and Python so all interfaces stay consistent.

---

## The 5 Soundness Invariants

`"unsolvable"` is a proof: no optimization may ever cause a winnable deal to be reported as `Outcome::Unsolvable`.

1. **Shortcuts never prove unsolvable:** Beam search, stall cutoffs, eager autoplay, timeouts, and cancellation may only return `Outcome::Solved` or `Outcome::GaveUp` — never `Outcome::Unsolvable`.
2. **Hash matches reachability:** Unlimited redeals omit `redeals_used` from the hash; symmetric groups/classes are canonicalized only when piles are genuinely interchangeable (derived from `EffectFlags::BREAKS_GROUP_SYMMETRY` and positional references in `mark_positional_sources`).
3. **Interior-sensitive piles hash in full:** Write-only sink hashing (top card + count) is disabled whenever any rule, `Cond`, or score inspects pile interiors (`EffectFlags::READS_PILE_INTERIOR`).
4. **Safe autoplay is strictly sound:** Autoplay to a foundation is enabled only when compiled `fits` tables prove no remaining card can ever need to build on it, and is disabled whenever `EffectFlags::DISABLES_SAFE_AUTOPLAY` is set (e.g., table cards affect redeals, refills, scores, jokers, or `Cond` hooks).
5. **Talon compression is strictly sound:** Folding stock deals into waste plays is disabled whenever `EffectFlags::DISABLES_TALON_COMPRESS` is set (e.g., `Cond` reads stock/waste emptiness or count, or stock deals trigger side effects).

---

## Checklist: Adding a New Rule Mechanic

1. Add fields/variants to `crates/dealbreaker/src/rules/` (preserve `#[non_exhaustive]` and `#[serde(default, skip_serializing_if = ...)]`).
2. Validate and compile in `game/compile/`, returning RFC 6901 JSON Pointer paths via `RulesError::at`.
3. Update `game/ir.rs` (`EffectFlags`) so symmetry, sink hashing, safe autoplay, and talon compression stay sound.
4. Wire move generation in `game/moves/` (`movable`, `can_place_impl`, `gen_actions_with_empty`, `gen_actions_unpruned`) and reversible execution in `game/play/` (`Op` journal undo must be exact).
5. Add **both**:
   - Fast unit tests in the relevant module (`cargo test -p dealbreaker --lib --profile fast`), and
   - A small-pack differential test in `crates/dealbreaker/tests/differential.rs` (~20–40 seeds comparing brute force vs `Auto`/`BestFirst`/`Dfs`).
6. Regenerate JSON Schemas and reference docs (`./scripts/gen-docs.sh`) and update `js/src/types.d.ts` if public JSON shapes changed.

---

## Fast Development Commands

```sh
# Fast unit tests (<1s after initial compile)
cargo test -p dealbreaker --lib --profile fast

# Targeted differential soundness test
cargo test -p dealbreaker --test differential --profile fast -- <test_name>

# Full workspace release test suite (includes all differential brute-force tests)
cargo test --workspace --release
cargo test -p dealbreaker --test fuzz_inputs --features internal-bench --release

# Micro-benchmarks (multi-sample median ± MAD, optional --json)
cargo bench -p dealbreaker --bench micro --features internal-bench -- --samples 11

# Local CI mirror (fmt, clippy, features, rustdoc, C ABI, TS types, docs, Python, audit)
./scripts/check-ci.sh
```
