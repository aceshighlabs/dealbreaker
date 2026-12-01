# Dealbreaker v2.0 Implementation Progress

Integration branch: `v2` (branched from `main` at `v1.4.0`, commit `f4fb0dc`).
Benchmark baseline: `docs/v1.4-baseline.json` (981 non-scored deals: 637 solved 64.9%, 138 uns, 206 gu, 28,192,305 states; 5 scored deals each for poker-squares 203.8 and cribbage-squares 61.8).

## Workstreams

| Phase | Workstream | Status | Branch / Commit | Notes |
| --- | --- | --- | --- | --- |
| 0 | Baseline, branch & `2.0.0-alpha.1` bump | done | `v2` | Captured `docs/v1.4-baseline.json`, bumped manifests to `2.0.0-alpha.1`, offline CI green |
| 1A | Split `solver.rs` -> `solver/*` + clock hook | done | `v2` (`0138297`) | 0% solve-rate/state delta vs `v1.4-baseline.json` |
| 1B | Split `dealbreaker-cli` + `protocol.rs` | done | `v2` (`8b5851f`) | All CLI & lib tests pass |
| 1C | Structured `RulesError` with JSON Pointer paths | done | `v2` (`53c0b57`) | `RulesError { path, kind, message }` + `RulesErrorKind` |
| 2A | `Cond` DSL, `Rules` v2 & `migrate-rules` | done | `v2-schema-ir` (`b3f1b7f`) | `Cond`/`Target`/`Cmp`, split `rules/*`, `migrate_v1_json`, `migrate-rules` |
| 2B | Compiled IR & `EffectFlags` | done | `v2-schema-ir` (`f619f9d`) | `game/ir.rs`, `EffectFlags`, `CompiledCond` lowering |
| 2C | Migrate 50 presets, tests & JSON schemas | done | `v2` (`ca2dd32`) | All 324 tests pass, 0% solve-rate/state delta vs baseline |
| 3A | IR-driven `moves/` & `play/` + unit tests | done | `v2` (`19f930a`) | 0 `unwrap`/`expect` in non-test `moves/`/`play/`, 330 tests pass |
| 3B | Flat internal `Board` + solver migration | done | `v2` (`06a48d6`) | `Board` + `BoardArena`, 0% solve-rate/state delta |
| 4A | WASM + JS/TS hardening | done | `v2` (`0187984`) | Protocol DTOs, `Date.now()` clock hook, `migrateRules`, v2 TS types, 15 JS tests + `tsc` |
| 4B | C FFI + sanitizers | done | `v2` (`24f4ab4`) | Protocol DTOs, `dealbreaker_migrate_rules`/`format_step`, hardened FFI, ASan/UBSan CI |
| 4C | Python PyO3 hardening | done | `v2` (`b03335d`) | Protocol DTOs, panic/poison-safe `run_interruptible`, `migrate_rules`, 15 pytest tests |
| 5A | Docs, migration guide & changelog | done | `v2` (`ac74856`) | Regenerated `docs/reference/*`, added `docs/how-to/migrate-v2.md`, updated `CHANGELOG.md`, VitePress build green |
| 5B | Perf audit, fuzzing & `v2.0.0` cut | done | `v2` (`a44c190`) | Expanded `fuzz_inputs.rs`, added `benches/micro.rs`, cut `2.0.0` manifests, full release verification |
