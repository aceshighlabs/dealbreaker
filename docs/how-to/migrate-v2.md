# Migrate from v1 to v2

Dealbreaker 2.0 introduces a composable condition DSL (`Cond`) for rule gating hooks, structured validation errors (`RulesError`) with RFC 6901 JSON Pointers, and an automated migrator for v1 rules JSON files across every interface.

> [!IMPORTANT]
> `Rules::from_json` in 2.0 strictly parses v2 JSON with **no implicit v1 fallback** (`#[serde(deny_unknown_fields)]`). Run your existing v1 rules files through `dealbreaker migrate-rules` (or the equivalent binding function) before compiling them with 2.0.

## Summary of Breaking Changes in 2.0.0

### 1. Unified `Cond` / `Target` / `Cmp` Gating Hooks

In v1, conditional gating across `GroupRules` and `StockRules` used 33 one-off boolean, string, and pair fields (such as `accept_when_stock_empty`, `moves_when_any_empty`, `refill_when_empty`, and `stock.only_when_empty`).

In v2, those legacy fields are removed and replaced by seven composable [`Cond`](/reference/rules-schema#cond) hooks:

| Struct | v2 Hook Field | When Evaluated |
|---|---|---|
| `GroupRules` | `can_accept_if` | Before placing card(s) onto a pile in this group |
| `GroupRules` | `can_empty_accept_if` | Before placing card(s) onto an empty pile in this group |
| `GroupRules` | `can_leave_if` | Before moving card(s) out of a pile in this group |
| `GroupRules` | `flip_if` | Before `auto_flip` turns up a newly exposed face-down card |
| `GroupRules` | `refill_if` | Before refilling an emptied pile from `refill_from` |
| `GroupRules` | `compact_if` | Before compacting / shifting into an emptied pile |
| `StockRules` | `can_deal_if` | Before dealing from the stock |

Each `Cond` composes [`Target`](/reference/rules-schema#target) references (`"self_pile"`, `"prev_pile"`, `"next_pile"`, `"stock"`, `"waste"`, `"source_left"`, `{ "group": ... }`, `{ "any_in": ... }`, `{ "all_in": ... }`, `{ "same_index": ... }`, `{ "slice": ... }`, `{ "pile": { "group": ..., "pile": ... } }`), [`Cmp`](/reference/rules-schema#cmp) operators (`"eq"`, `"ne"`, `"lt"`, `"le"`, `"gt"`, `"ge"`), and boolean combinators (`not`, `all`, `any`).

### 2. Structured `RulesError` with JSON Pointers

In v1, `RulesError` was a tuple struct `RulesError(pub String)`. In v2, `RulesError` is a `#[non_exhaustive]` struct:

- `path: String` — RFC 6901 JSON Pointer to the offending field (e.g. `"/groups/0/refill_from/0"`), or `""` for root-level errors.
- `kind: RulesErrorKind` — machine-readable error category (`UnknownGroup`, `DuplicateGroup`, `InvalidCount`, `IncompatibleRules`, `CapacityExceeded`, `InvalidValue`).
- `message: String` — human-readable description.

Its `Display` format is `"invalid rules at <path>: <message>"` (or `"invalid rules: <message>"` when `path` is empty), which surfaces directly in CLI errors, JS exceptions, Python `ValueError` messages, and `dealbreaker_last_error()` in C.

### 3. Module & API Cleanups

- **Removed no-op `json` Cargo feature:** JSON serialization and deserialization are now always enabled on `dealbreaker`; remove `features = ["json"]` from your `Cargo.toml` if present.
- **Rules module split:** `dealbreaker::rules` is organized into `cond`, `deal`, `group`, `stock`, and `migrate` submodules, all re-exported from `dealbreaker::rules` (and `dealbreaker::*`) for normal callers.
- **Cooperative clock support for `timeout_ms`:** `dealbreaker-wasm` now enforces `SolveOptions::timeout_ms` across all WebAssembly search endpoints (`solve()`, `best()`, `hint()`, `hints()`, `grade()`, `findDeal()`, and `lastWinnable()`) via `Date.now()` using hidden `*_with_clock` entry points.
- **New `Step` variants and `StateData.aux`:** `Step` includes `pick`, `deal_secondary`, and `extract` variants, and `StateData` exposes optional `aux?: [number, number]` counters across TS/Python/schema types.

## Automated JSON Migration

Every Dealbreaker interface exposes the same idempotent v1 → v2 JSON converter. Migrating an already-v2 rules file is a safe no-op.

::: code-group

```sh [CLI]
# Write migrated v2 JSON to stdout
dealbreaker migrate-rules my-game-v1.json > my-game-v2.json

# Migrate a file in place
dealbreaker migrate-rules my-game.json --in-place

# Read from stdin (cannot be combined with --in-place)
cat my-game-v1.json | dealbreaker migrate-rules -
```

```rust [Rust]
use dealbreaker::{Game, Rules};
use dealbreaker::rules::migrate::migrate_v1_json;

let v1: serde_json::Value = serde_json::from_str(&v1_json_str)?;
let v2_val = migrate_v1_json(&v1)?;
let rules: Rules = serde_json::from_value(v2_val)?;
let game = Game::new(rules)?;
```

```ts [JavaScript / TypeScript]
import { init, migrateRules, Solver } from "dealbreaker";
import { WorkerSolver } from "dealbreaker/worker";

await init(); // optional in Node.js
const v2Rules = migrateRules(v1RulesObjectOrJson);
const solver = new Solver(v2Rules);

// Or inside a dedicated Web Worker:
const v2FromWorker = await WorkerSolver.migrateRules(v1RulesObjectOrJson);
```

```python [Python]
from dealbreaker import Solver, migrate_rules

v2_rules = migrate_rules(v1_rules_dict_or_json)
solver = Solver(v2_rules)
```

```c [C ABI]
char *v2_json = dealbreaker_migrate_rules(v1_rules_json);
if (!v2_json) {
    fprintf(stderr, "migration failed: %s\n", dealbreaker_last_error());
    return 1;
}
DealbreakerSolver *solver = dealbreaker_solver_new(v2_json);
dealbreaker_string_free(v2_json);
```

:::

### Before & After Example

Here is a v1 rules file using legacy gating fields on `groups[*]` and `stock`:

```json
{
  "name": "Gated Example",
  "groups": [
    { "name": "stock", "kind": "stock" },
    { "name": "waste", "kind": "waste" },
    {
      "name": "foundation",
      "kind": "foundation",
      "count": 4,
      "accept_when_stock_empty": true
    },
    {
      "name": "tableau",
      "kind": "tableau",
      "count": 4,
      "moves_when_any_empty": "waste"
    }
  ],
  "stock": {
    "to": "waste",
    "only_when_empty": true
  },
  "deal": [
    { "to": "tableau", "count": 4 },
    { "to": "stock", "rest": true }
  ]
}
```

After running `dealbreaker migrate-rules`:

```json
{
  "name": "Gated Example",
  "groups": [
    { "name": "stock", "kind": "stock" },
    { "name": "waste", "kind": "waste" },
    {
      "name": "foundation",
      "kind": "foundation",
      "count": 4,
      "can_accept_if": { "empty": "stock" }
    },
    {
      "name": "tableau",
      "kind": "tableau",
      "count": 4,
      "can_leave_if": { "empty": { "any_in": "waste" } }
    }
  ],
  "stock": {
    "to": "waste",
    "can_deal_if": { "empty": { "all_in": "waste" } }
  },
  "deal": [
    { "to": "tableau", "count": 4 },
    { "to": "stock", "rest": true }
  ]
}
```

## Legacy Field Reference Table

If you are migrating rules manually or generating rules JSON from another tool, use this mapping:

| Legacy v1 Field | v2 Hook | Equivalent `Cond` JSON |
|---|---|---|
| `accept_when_stock_empty: true` | `can_accept_if` | `{"empty": "stock"}` |
| `accept_when_waste_empty: true` | `can_accept_if` | `{"empty": "waste"}` |
| `accept_only_when_empty: true` | `can_accept_if` | `{"empty": "self_pile"}` |
| `accept_first_round_only: true` | `can_accept_if` | `{"round": {"cmp": "eq", "n": 0}}` |
| `accept_when_same_index_empty: "g"` | `can_accept_if` | `{"any": [{"from": {"same_index": "g"}}, {"empty": {"same_index": "g"}}]}` |
| `accept_when_piles_full: {"group": "g"}` | `can_accept_if` | `{"full": {"all_in": "g"}}` (or `{"full": {"pile": {"group": "g", "pile": i}}}` per listed index) |
| `requires_same_index_non_empty: "g"` | `can_accept_if` | `{"non_empty": {"same_index": "g"}}` |
| `requires_same_index_groups_non_empty: [...]` | `can_accept_if` | `{"all": [{"non_empty": {"same_index": g}}, ...]}` |
| `min_accept_len: N` | `can_accept_if` | `{"card_count": {"target": "self_pile", "cmp": "ge", "n": N}}` |
| `from_requires_left_empty: true` | `can_accept_if` | `{"empty": "source_left"}` |
| `empty_needs_group_empty: "g"` | `can_empty_accept_if` | `{"any": [{"not": {"from": "waste"}}, {"empty": {"all_in": "g"}}]}` |
| `empty_requires_same_index_non_empty: "g"` | `can_empty_accept_if` | `{"non_empty": {"same_index": "g"}}` |
| `requires_prev_non_empty: true` | `can_empty_accept_if` | `{"any": [{"pile_index": {"cmp": "eq", "n": 0}}, {"non_empty": "prev_pile"}]}` |
| `empty_needs_first_full: true` | `can_empty_accept_if` | `{"full": {"pile": {"group": "<self>", "pile": 0}}}` |
| `moves_when_stock_empty: true` | `can_leave_if` | `{"empty": "stock"}` |
| `moves_when_any_empty: "g"` | `can_leave_if` | `{"empty": {"any_in": "g"}}` |
| `moves_when_same_index_empty: "g"` | `can_leave_if` | `{"empty": {"same_index": "g"}}` |
| `moves_when_slice_empty: "g"` | `can_leave_if` | `{"empty": {"slice": "g"}}` |
| `moves_when_group_cards_at_least: ["g", N]` | `can_leave_if` | `{"card_count": {"target": {"group": "g"}, "cmp": "ge", "n": N}}` |
| `flip_when_any_empty: "g"` | `flip_if` | `{"empty": {"any_in": "g"}}` |
| `flip_when_same_index_full: "g"` | `flip_if` | `{"full": {"same_index": "g"}}` |
| `flip_when_same_index_non_empty: "g"` | `flip_if` | `{"non_empty": {"same_index": "g"}}` |
| `flip_after_prev_empty: true` | `flip_if` | `{"any": [{"pile_index": {"cmp": "eq", "n": 0}}, {"empty": "prev_pile"}]}` |
| `flip_when_all_at_most: N` | `flip_if` | `{"max_pile_len": {"group": "<self>", "cmp": "le", "n": N}}` |
| `flip_when_dealt_out: true` | `flip_if` | `{"all": [{"empty": "stock"}, {"empty": "waste"}]}` |
| `refill_when_stock_at_most: N` | `refill_if` | `{"stock_cards": {"cmp": "le", "n": N}}` |
| `refill_when_empty: "g"` | `refill_if` | `{"empty": {"all_in": "g"}}` |
| `compact_when_stock_empty: true` | `compact_if` | `{"empty": "stock"}` |
| `stock.require_no_empty: true` | `stock.can_deal_if` | `{"non_empty": ...}` across deal targets (accounting for `piles`, `piles_per_round`, `final_to`, `top_up_group_to`) |
| `stock.require_no_empty_group: "g"` | `stock.can_deal_if` | `{"non_empty": {"all_in": "g"}}` |
| `stock.require_group_empty: "g"` | `stock.can_deal_if` | `{"empty": {"all_in": "g"}}` |
| `stock.only_when_empty: true` | `stock.can_deal_if` | `{"empty": ...}` across deal targets (accounting for `top_up_group_to`) |
| `stock.only_when_empty_first_round: true` | `stock.can_deal_if` | `{"any": [{"round": {"cmp": "ne", "n": 0}}, {"empty": ...}]}` |

When multiple legacy fields targeted the same hook, `migrate_v1_json` combines them with `Cond::All` (or merges into an existing `can_*_if` hook).

## Rust API Migration Notes

### Handling `RulesError`

Replace tuple destructuring (`let RulesError(msg) = err;`) with field access or `RulesErrorKind` matching:

```rust
use dealbreaker::{Game, Rules, RulesError, RulesErrorKind};

fn compile(rules: Rules) -> Result<Game, RulesError> {
    Game::new(rules)
}

// Inspect structured fields:
if let Err(err) = compile(rules) {
    eprintln!("Error ({:?}) at {}: {}", err.kind, err.path, err.message);
    match err.kind {
        RulesErrorKind::UnknownGroup => { /* highlight missing group */ }
        RulesErrorKind::InvalidCount => { /* highlight zero/negative count */ }
        _ => {}
    }
}
```

To construct an error in custom code or tests, use `RulesError::at(path, kind, message)` instead of `RulesError(...)`.

### Building `Cond` Hooks in Rust

`GroupRules` and `StockRules` provide builder methods `.can_accept_if(Cond)`, `.can_empty_accept_if(Cond)`, `.can_leave_if(Cond)`, `.flip_if(Cond)`, `.refill_if(Cond)`, `.compact_if(Cond)`, and `StockRules::can_deal_if(Cond)`:

```rust
use dealbreaker::{Cmp, Cond, GroupRules, PileKind, StockRules, Target};

let tableau = GroupRules::new("tableau", PileKind::Tableau)
    .count(4)
    .can_leave_if(Cond::Empty(Target::AnyIn("waste".into())))
    .can_empty_accept_if(Cond::Any(vec![
        Cond::PileIndex { cmp: Cmp::Eq, n: 0 },
        Cond::NonEmpty(Target::PrevPile),
    ]));

let stock = StockRules::to("waste")
    .can_deal_if(Cond::Empty(Target::AllIn("waste".into())));
```

Remember that `Cond`, `Target`, `Cmp`, `RulesError`, and `RulesErrorKind` are `#[non_exhaustive]`—include a wildcard arm (`_ => ...`) when matching on them.

### Cooperative Timeouts (`*_with_clock`)

Standard Rust callers continue to use `solve`, `solve_with_cancel`, `maximize`, `maximize_with_cancel`, `hint`, `hints`, `grade`, `find_deal`, `last_winnable`, and `SolveOptions::timeout_ms`. For `wasm32` or custom environments without `std::time::Instant`, hidden `*_with_clock` entry points (`solver::{solve_with_clock, maximize_with_clock, last_winnable_with_clock}`, `hint::{hint_with_clock, hints_with_clock}`, `grade::{grade_with_clock, find_deal_with_clock}`) accept an optional `now_ms` clock callback alongside `cancel: Option<&AtomicBool>`.
