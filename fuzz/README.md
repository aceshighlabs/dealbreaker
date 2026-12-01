# Fuzzing Dealbreaker

This directory contains [`cargo-fuzz`](https://github.com/rust-fuzz/cargo-fuzz) (libFuzzer) targets for untrusted JSON inputs, complementing the deterministic mutation tests in `crates/dealbreaker/tests/fuzz_inputs.rs`.

## Targets

- **`rules_and_state`** — fuzzes `Rules::from_json`, `Game::new`, `deal`, `legal_steps`, `play_step`, bounded `solve`, `state_from_json`, `hint_state_from_json`, and `Step` deserialization.
- **`migrate_rules`** — fuzzes `migrate_v1_json` for crash freedom, idempotency, and `Game::new` compilation.

## Running locally

Requires a nightly Rust toolchain and `cargo-fuzz`:

```sh
cargo install cargo-fuzz
```

Seed the corpus with the built-in presets (optional, speeds up coverage discovery):

```sh
mkdir -p fuzz/corpus/rules_and_state fuzz/corpus/migrate_rules
cp crates/dealbreaker/presets/*.json fuzz/corpus/rules_and_state/
cp crates/dealbreaker/presets/*.json fuzz/corpus/migrate_rules/
```

Run a target:

```sh
cargo +nightly fuzz run rules_and_state -- -max_total_time=60
cargo +nightly fuzz run migrate_rules -- -max_total_time=60
```
