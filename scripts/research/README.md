# Dealbreaker Research Artifact Kit

Reproducible scripts for solitaire solvability, imperfect-information gap, and seed-for-seed cross-verification experiments using Dealbreaker.

## Methodological Guardrails
1. **Conservative 95% Wilson CIs:** Timed-out (`unknown`) deals are never discarded. Winnability intervals are reported as `[wilson_lo(solved, n), wilson_hi(solved + unknown, n)]`.
2. **Exact Provenance:** Every JSON output records the contiguous seed range and exact search options (`solvitaire_audit` also records the rule hash `rule_fnv64` and PRNG `mt19937`/`microsoft`/`dealbreaker`).
3. **Zero Contradiction Tolerance:** When comparing against an external solver CSV via `--compare-csv`, any `Solved` vs. `Unsolvable` disagreement is flagged with the full replayable step trace for immediate adjudication.

Chart generation scripts require Python 3.10+ and `matplotlib` (`pip install -r scripts/research/requirements.txt`).

## 1. Imperfect-Information Gap Benchmark (Phase 1)

Compares thoughtful solvability (upper bound) against L0 Heuristic, L1 PIMC, and L2 Belief-PIMC on identical seeds:

```bash
cargo run --release -p dealbreaker --features parallel --example info_gap_bench -- \
  --games klondike,klondike-draw3,canfield,easthaven,yukon,spider-1suit,pyramid,tripeaks \
  --seeds 1..=100 --solve-budget 300000 --pimc-samples 8 --pimc-budget 10000 \
  --policies l0,l1,l2 --out info_gap_100.json

python3 scripts/research/info_gap_report.py info_gap_100.json --chart info_gap_100.png
```

## 2. Full-Taxonomy Atlas & Monotonic Rule-Lattice Sweeps (Phase 3)

Evaluates all 50 presets (thoughtful winnability, fair-play forgivingness, shortened length, and point-of-no-return) and sweeps monotonic FreeCell/Klondike/Spider rule lattices:

```bash
cargo run --release -p dealbreaker --features parallel --example landscape_atlas -- \
  --seeds 1..=100 --max-states 150000 --ponr-samples 15 --out landscape_atlas.json

cargo run --release -p dealbreaker --features parallel --example lattice_sweep -- \
  --seeds 1..=150 --max-states 150000 --out lattice_sweep.json

python3 scripts/research/phase3_report.py \
  --atlas landscape_atlas.json --lattice lattice_sweep.json --out-dir charts/
```

## 3. Seed-for-Seed `mt19937` Cross-Verification & Open-CI Tightening (Phase 4)

Runs reproducible C++11 `std::mt19937` deals (with optional Draw-1 relaxation unsolvability proving via `--relaxation` and optional external CSV cross-checking via `--compare-csv`):

```bash
cargo run --release -p dealbreaker --features parallel --example solvitaire_audit -- \
  --game klondike-draw3 --rng mt19937 --seeds 1..=2000 --max-states 300000 \
  --relaxation --out audit_klondike_draw3.json

# Optional seed-for-seed comparison against an external CSV (columns: seed,outcome):
cargo run --release -p dealbreaker --features parallel --example solvitaire_audit -- \
  --game klondike --rng mt19937 --seeds 1..=10000 --max-states 500000 \
  --compare-csv external_klondike.csv --out audit_klondike.json

# Aggregate multiple audit JSON files into a Markdown table + CI chart:
python3 scripts/research/audit_report.py audit_*.json --chart audit_cis.png
```

## 4. Standalone Wilson CI Calculator

```bash
python3 scripts/research/wilson.py 2119 6231 1650
```
