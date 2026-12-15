# Solvability Research & Cross-Verification

Dealbreaker is designed not only for single-deal solving and fair hints, but also for reproducible solitaire solvability research — building on the benchmark established by Blake & Gent (*"The Winnability of Klondike Solitaire and Many Other Patience Games"*, JAIR 2026, **Solvitaire**).

All winnability intervals below are **conservative 95% Wilson score intervals** (`[wilson_lo(solved, n), wilson_hi(solved + unknown, n)]`): timed-out (`unknown`) deals are never discarded or re-seeded.

## 1. The Imperfect-Information Gap (Fair Play vs. Thoughtful Winnability)

Thoughtful winnability (`solve`, which sees face-down cards) is only an upper bound on what a fair player can achieve. Using `play_fair` on **100 shared seeds (`1..=100`)** across 8 hidden-card presets, we compared the thoughtful upper bound (`max_states = 300,000`) against three non-peeking agents:

- **L0 Heuristic:** 400-state visible-only best-first playout (`FairPlayPolicy::Heuristic`).
- **L1 PIMC:** 8 determinizations × 10,000 states (`FairPlayPolicy::Pimc`), resampling all face-down cards on every decision, with visible-only heuristic fallback.
- **L2 Belief-PIMC:** Exact revealed-card tracking across stock/waste cycles (`BeliefState`) + leak-proof information-gain tie-breaking + visible-only heuristic fallback (`FairPlayPolicy::BeliefPimc`, 8 × 10,000 states).

![Imperfect-Information Gap across 8 hidden-card solitaire games](../research-info-gap.png)

| Game | Deals | Solved | Unsolv. | Unk. | Thoughtful 95% CI | L0 Heuristic | L1 PIMC | L2 Belief-PIMC | L2 Capture % |
|---|---:|---:|---:|---:|---|---:|---:|---:|---:|
| `klondike` | 100 | 91 | 2 | 7 | `[83.8%, 99.4%]` | 34.0% | 38.0% | **53.0%** | **58.2%** (53/91) |
| `klondike-draw3` | 100 | 83 | 8 | 9 | `[74.5%, 95.9%]` | 20.0% | 11.0% | **29.0%** | **34.9%** (29/83) |
| `canfield` | 100 | 88 | 10 | 2 | `[80.2%, 94.5%]` | 36.0% | 14.0% | **38.0%** | **43.2%** (38/88) |
| `easthaven` | 100 | 80 | 18 | 2 | `[71.1%, 88.3%]` | **53.0%** | 32.0% | 35.0% | 43.8% (35/80) |
| `yukon` | 100 | 87 | 4 | 9 | `[79.0%, 98.4%]` | **42.0%** | 32.0% | 30.0% | 34.5% (30/87) |
| `spider-1suit` | 100 | 99 | 0 | 1 | `[94.6%, 100.0%]` | 48.0% | 46.0% | **49.0%** | 48.5% (48/99) |
| `pyramid` | 100 | 57 | 23 | 20 | `[47.2%, 84.2%]` | 20.0% | 52.0% | **53.0%** | **93.0%** (53/57) |
| `tripeaks` | 100 | 98 | 0 | 2 | `[93.0%, 100.0%]` | **63.0%** | 47.0% | 47.0% | 48.0% (47/98) |

Key takeaways:

- **Belief tracking dominates in stock-recycling games:** Remembering cards seen in the waste pile across recycles lifts PIMC by **+15 pp** on *Klondike Draw 1* (`38% → 53%`, beating L0 by +19 pp), **2.6×** on *Klondike Draw 3* (`11% → 29%`), and **2.7×** on *Canfield* (`14% → 38%`).
- **Near-zero information gap in Pyramid:** L2 Belief-PIMC wins `53/100` deals — capturing **93.0% (`53/57`)** of thoughtfully solvable deals (vs. 20% for L0 heuristic).
- **Non-recycling deep trees:** In `easthaven`, `yukon`, and `tripeaks`, L0's 400-state visible-only lookahead still outperforms 8-sample PIMC, highlighting sample count and belief-aware rollouts as the next lever.

## 2. Cracking Unsolvability: `klondike-deal-3-anysuitnospace`

Blake & Gent (Section 9) highlighted `klondike-deal-3-anysuitnospace` (*Klondike Draw-3* with `any-suit` building and unfillable spaces, `EmptyRule::None`) as Solvitaire's sharpest algorithmic failure: **97.48% of 1,000,000 deals timed out**.

Combining Dealbreaker's compile-time-verified **Cyclic Blocking-Graph Deadlock Detector** (verified by brute-force differential tests), **Stronger Theorem 4** (forced foundation follow-up on indistinguishable partial-pile splits), and the **Draw-1 Relaxation Prover** (`solve_with_relaxation`), Dealbreaker resolves nearly 4 in 5 deals in 10 minutes on a laptop:

| Metric | Solvitaire (1,000,000 deals) | Dealbreaker (5,000 `mt19937` deals, 10.4 min) |
|---|---:|---:|
| Solved | `24,068` (`2.41%`) | **`770` (`15.40%`)** |
| Proven Unsolvable | `1,134` (`0.11%`) | **`3,163` (`63.26%`)** |
| Unknown (Timeout) | `974,798` (`97.48%`) | **`1,067` (`21.34%`)** |
| **Resolved Rate** | `2.52%` | **`78.66%`** |
| **Conservative 95% Wilson CI** | `[2.38%, 99.89%]` (`97.51 pp`) | **`[14.43%, 38.09%]` (`23.66 pp`)** |
| Mean Time per Deal | — | **`0.1245 s/deal`** |

On the Draw-1 variant (`Klondike SP ×, BP *`, 10,000 deals at 250k states), Dealbreaker resolves **83.50%** of deals (`2,119` solved, `6,231` proven unsolvable, `1,650` unknown; conservative 95% CI `[20.40%, 38.64%]`) at `0.073 s/deal`, while adding zero runtime overhead on open games like FreeCell (`deadlock_config = None` at compile time).

## 3. Independent Cross-Verification Against Solvitaire

### Exact Seed-for-Seed Audit: Microsoft FreeCell (`seeds 1..=10,000`)

Comparing Dealbreaker directly against Solvitaire's published `freecell-first10k-solvitaire-5m-cormac-26Jun2024-smart.csv.gz` (`doi:10.6084/m9.figshare.8311070.v7`) on the exact same 10,000 Microsoft FreeCell deals:

| Metric | Solvitaire (`smart`) | Dealbreaker (`v2.0.0`) |
|---|---:|---:|
| Deals compared | `10,000` | `10,000` |
| Solved | `10,000` (`100.00%`) | `10,000` (`100.00%`) |
| **Seed-for-seed contradictions** | — | **`0` / `10,000`** |
| Total time | `1,541.55 s` CPU (`0.1542 s/deal`) | **`30.9 s` wall (`0.0031 s/deal`)** |

### 12-Game `mt19937` Cross-Verification Suite (`28,000` Deals)

Using Dealbreaker's portable C++11 `std::mt19937` deal generator (`mt19937_deal`, verified against the canonical C++11 10,000th output `4123659995`), we evaluated 28,000 deals across 12 overlapping games:

![Phase 4 mt19937 Cross-Verification & Open-CI Suite](../research-mt19937-cis.png)

| Game (Solvitaire / Dealbreaker) | Solvitaire 95% CI (N) | Dealbreaker 95% CI (N) | Agreement |
|---|---|---|---|
| `free-cell` / `freecell` | `[99.9987%, 99.9991%]` (10M) | `[99.81%, 100.00%]` (2k) | Exact overlap |
| `klondike-deal-1` / `klondike` | `[90.36%, 90.59%]` (1M) | `[86.45%, 97.57%]` (2k) | Exact overlap |
| `klondike` / `klondike-draw3` | `[81.86%, 82.03%]` (1M) | `[76.59%, 89.87%]` (2k) | Exact overlap |
| `beleaguered-castle` | `[68.07%, 68.27%]` (2M) | `[58.95%, 71.98%]` (1k) | Exact overlap |
| `king-albert` | `[68.45%, 68.63%]` (2M) | `[60.77%, 73.82%]` (1k) | Exact overlap |
| `streets-and-alleys` | `[51.00%, 51.37%]` (2M) | `[37.11%, 57.07%]` (1k) | Exact overlap |
| `black-hole` | `[86.92%, 86.97%]` (10M) | `[57.28%, 88.31%]` (2k) | Exact overlap |
| `golf` | `[45.08%, 45.14%]` (10M) | `[18.58%, 88.21%]` (5k) | Exact overlap |
| `klondike-deal-3-anysuitnospace` | `[2.38%, 99.89%]` (1M) | **`[14.43%, 38.09%]`** (5k) | **Dealbreaker 4.1× tighter** |
| `canfield` | `[71.21%, 71.28%]` (10M) | `[82.43%, 89.92%]` (2k) | Rule difference (Draw-3 vs. Draw-1 / reserve) |

## 4. Reproducing These Results

All benchmark runners and analysis scripts live in the repository under `crates/dealbreaker/examples/` and `scripts/research/`:

```bash
# Phase 1: Imperfect-Information Gap (Thoughtful vs. L0 / L1 / L2)
cargo run --release -p dealbreaker --features parallel --example info_gap_bench -- \
  --seeds 1..=100 --solve-budget 300000 --pimc-samples 8 --pimc-budget 10000 \
  --policies l0,l1,l2 --out info_gap_100.json
python3 scripts/research/info_gap_report.py info_gap_100.json --chart info_gap_100.png

# Phase 4: mt19937 audit + optional Draw-1 relaxation + optional external CSV diff
cargo run --release -p dealbreaker --features parallel --example solvitaire_audit -- \
  --game klondike-draw3 --rng mt19937 --seeds 1..=2000 --max-states 300000 \
  --relaxation --out audit_klondike_draw3.json
python3 scripts/research/audit_report.py audit_*.json --chart audit_cis.png
```
