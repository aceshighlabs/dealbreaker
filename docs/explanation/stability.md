# Stability & SemVer (2.x)

Dealbreaker follows **Semantic Versioning** across its Rust crate, CLI, npm package, Python wheels, and JSON formats:

* **JSON Rules compatibility:** Any valid 2.0 Rules JSON file remains valid and keeps the same semantics across all 2.x releases. (To upgrade 1.x rules JSON files to 2.0, see the [v1 to v2 Migration Guide](/how-to/migrate-v2) and `dealbreaker migrate-rules`.)
* **Rust `#[non_exhaustive]` types:** Public rule structs and enums are marked `#[non_exhaustive]` so new fields and variants can be added in minor releases without breaking callers. Construct them via constructors (`Rules::new`, `GroupRules::new`, `Build::new`) or JSON, and include a wildcard arm when matching rule enums.
* **Verdict stability:** Heuristic improvements and search tuning in minor/patch releases may change solution paths or speed, never whether a deal is judged solvable or unsolvable.
* **Version parity:** `Cargo.toml`, `js/package.json`, and `crates/dealbreaker-py/pyproject.toml` always share the same version number, verified in CI.

See [`CHANGELOG.md`](https://github.com/aceshighlabs/dealbreaker/blob/main/CHANGELOG.md) for the full release history.
