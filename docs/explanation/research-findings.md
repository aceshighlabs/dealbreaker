# Solvability Research & Cross-Verification

Dealbreaker isn't just for solving individual deals — it is built for reproducible solitaire research, building on Blake & Gent's landmark *Solvitaire* study (*"The Winnability of Klondike Solitaire and Many Other Patience Games"*, JAIR 2026).

### How to Read the Numbers

- **Thoughtful winnability** (`solve`): The solver can see face-down cards. This answers *"could a player with X-ray vision win this deal?"* — a theoretical upper bound.
- **Fair-play win rate** (`play_fair`): The solver plays without peeking at hidden cards, showing what is achievable in real play.
- **Honest 95% confidence ranges**: When a deal hits the search limit (`unknown`), we never throw it away or re-roll it. Instead, we count timeouts as losses for the lower bound and as wins for the upper bound using a conservative 95% Wilson interval. Wide ranges mean the solver ran out of budget on too many deals; narrow ranges mean we know the true win rate accurately.

---

## 1. Hidden Cards: Theory vs. Real Play

Most solitaire studies measure *thoughtful* winnability, where the solver sees every card. To measure the gap between theory and real play, we ran **100 shared deals (`seeds 1..=100`)** across 8 hidden-card games and compared the thoughtful upper bound (`max_states = 300,000`) against three non-peeking players:

- **L0 — Fast Heuristic:** Looks ahead a few moves using only visible cards (`400` states per move).
- **L1 — Sampling (PIMC):** Guesses 8 random arrangements of the hidden cards on every turn, solves each, and picks the move that wins most often (`8 × 10,000` states).
- **L2 — Memory-Aware Sampling (Belief-PIMC):** Same as L1, but remembers cards already seen in the stock/waste cycle and breaks ties in favor of moves that reveal new information.

![Imperfect-Information Gap across 8 hidden-card solitaire games](../research-info-gap.png)

| Game | Deals | Solved | Unsolv. | Unk. | Thoughtful 95% CI | L0 Heuristic | L1 Sampling | L2 Belief-Sampling | L2 Capture % |
|---|---:|---:|---:|---:|---|---:|---:|---:|---:|
| `klondike` | 100 | 91 | 2 | 7 | `[83.8%, 99.4%]` | 34.0% | 38.0% | **53.0%** | **58.2%** (53/91) |
| `klondike-draw3` | 100 | 83 | 8 | 9 | `[74.5%, 95.9%]` | 20.0% | 11.0% | **29.0%** | **34.9%** (29/83) |
| `canfield` | 100 | 88 | 10 | 2 | `[80.2%, 94.5%]` | 36.0% | 14.0% | **38.0%** | **43.2%** (38/88) |
| `easthaven` | 100 | 80 | 18 | 2 | `[71.1%, 88.3%]` | **53.0%** | 32.0% | 35.0% | 43.8% (35/80) |
| `yukon` | 100 | 87 | 4 | 9 | `[79.0%, 98.4%]` | **42.0%** | 32.0% | 30.0% | 34.5% (30/87) |
| `spider-1suit` | 100 | 99 | 0 | 1 | `[94.6%, 100.0%]` | 48.0% | 46.0% | **49.0%** | 48.5% (48/99) |
| `pyramid` | 100 | 57 | 23 | 20 | `[47.2%, 84.2%]` | 20.0% | 52.0% | **53.0%** | **93.0%** (53/57) |
| `tripeaks` | 100 | 98 | 0 | 2 | `[93.0%, 100.0%]` | **63.0%** | 47.0% | 47.0% | 48.0% (47/98) |

**What stands out:**

- **Memory matters when you cycle the deck:** Remembering cards seen in the waste pile boosts sampling win rates from `38% → 53%` in *Klondike Draw 1*, `11% → 29%` in *Klondike Draw 3*, and `14% → 38%` in *Canfield*.
- **Pyramid has almost no hidden-card penalty:** Belief-sampling wins `53/100` deals — **93.0% (`53/57`)** of all thoughtfully winnable deals.
- **Deep-tree games still favor lookahead:** In *East Haven*, *Yukon*, and *TriPeaks*, the simple L0 heuristic still beats 8-sample PIMC, showing that more samples or deeper rollouts are needed there.

---

## 2. Cracking a Classic Unsolvable Variant: `klondike-deal-3-anysuitnospace`

In Blake & Gent's paper, *Klondike Draw-3* with any-suit building and no empty-column refills (`klondike-deal-3-anysuitnospace`) was Solvitaire's hardest failure case: **97.48% of 1,000,000 deals timed out** because the search wandered through endless cycles without realizing the game was already dead.

Dealbreaker combines three exact techniques — a compile-time-verified **cyclic deadlock detector** (catching cards that permanently block each other), **forced foundation follow-up** on equivalent partial-pile moves, and a **Draw-1 relaxation prover** (`solve_with_relaxation`, which proves Draw-3 deals unsolvable if even Draw-1 can't win) — to resolve nearly **4 in 5 deals in 10 minutes on a laptop**:

| Metric | Solvitaire (1,000,000 deals) | Dealbreaker (5,000 `mt19937` deals, 10.4 min) |
|---|---:|---:|
| Solved | `24,068` (`2.41%`) | **`770` (`15.40%`)** |
| Proven Unsolvable | `1,134` (`0.11%`) | **`3,163` (`63.26%`)** |
| Unknown (Timeout) | `974,798` (`97.48%`) | **`1,067` (`21.34%`)** |
| **Resolved Rate** | `2.52%` | **`78.66%`** |
| **Conservative 95% Wilson CI** | `[2.38%, 99.89%]` (`97.51 pp`) | **`[14.43%, 38.09%]` (`23.66 pp`)** |
| Mean Time per Deal | — | **`0.1245 s/deal`** |

On the Draw-1 version (`Klondike SP ×, BP *`, 10,000 deals at 250k states), Dealbreaker resolves **83.50%** of deals (`2,119` solved, `6,231` proven unsolvable, `1,650` unknown; 95% CI `[20.40%, 38.64%]`) at `0.073 s/deal`, with zero runtime overhead on open games like FreeCell.

---

## 3. Cross-Checking Against Solvitaire

### Seed-for-Seed Audit: Microsoft FreeCell (`seeds 1..=10,000`)

Comparing Dealbreaker directly against Solvitaire's published results (`freecell-first10k-solvitaire-5m-cormac-26Jun2024-smart.csv.gz`, `doi:10.6084/m9.figshare.8311070.v7`) on the exact same 10,000 Microsoft FreeCell deals:

| Metric | Solvitaire (`smart`) | Dealbreaker (`v2.0.0`) |
|---|---:|---:|
| Deals compared | `10,000` | `10,000` |
| Solved | `10,000` (`100.00%`) | `10,000` (`100.00%`) |
| **Seed-for-seed contradictions** | — | **`0` / `10,000`** |
| Total time | `1,541.55 s` CPU (`0.1542 s/deal`) | **`30.9 s` wall (`0.0031 s/deal`)** |

### 10-Game Cross-Verification (`23,000` `mt19937` Deals)

Using the same C++11 `std::mt19937` deal generator (verified against the canonical 10,000th output `4123659995`), we checked 23,000 deals across 10 overlapping games:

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

---

## 4. Mapping All 50 Games: Winnability, Playability & Rule Cliffs

### All 50 Presets at a Glance

Evaluating all 50 built-in presets (`seeds 1..=100`, `max_states = 150,000`, `shorten = true`, completed in **3m 55s**) covers game families Solvitaire did not model — finite-redeal, pairing/removal, multi-deck, shuffle-redeal, and points games:

![Full-Taxonomy Winnability Atlas across 48 win/loss presets](../research-taxonomy-atlas.png)

For the 2 scored games (`N = 100`):
- **`poker-squares`:** mean optimal score **`190.2`**, median **`183.0`**, range **`[127, 325]`**.
- **`cribbage-squares`:** mean optimal score **`71.4`**, median **`72.0`**, range **`[52, 101]`**.

### Why "Winnable" Doesn't Mean "Easy"

Thoughtful winnability alone groups very different games together. Comparing it against fair-play win rate, shortened solution length, and **point of no return** (how early a typical mistake becomes fatal) separates them cleanly:

![2D Solvability x Playability Landscape](../research-2d-landscape.png)

- **Same theoretical win rate, completely different feel:** `freecell` (`100%` solved), `la-belle-lucie` (`100%`), `montana` (`99%`), and `spider-2suit` (`89%`) are all nearly 100% winnable in theory, yet fair-play win rates drop from **`55%` → `17%` → `20%` → `6%`**.
- **Early vs. late blunders:** Fatal mistakes happen late in `klondike` (median step **113**) and `spider-1suit` (**150**), but much earlier in `klondike-draw3` (step **21**), `klondike-vegas` (step **18**), `bakers-game` (step **3**), and `spider` (step **2**).
- **Rare wins, but forgiving when winnable:** `elevens` (`14%` solved, `100%` capture) and `russian` (`12%` solved, `91.7%` capture) rarely deal a winnable hand, but almost every winnable hand is won without peeking.

### How Small Rule Tweaks Cause Sharp Cliffs

Using rule monotonicity (if a stricter rule set wins, every looser variant on that seed also wins; if a looser rule set loses, every stricter variant also loses), we swept **72 rule variants × 150 shared seeds = 10,800 evaluations in 2m 12s** — skipping **58.4%** of solves on FreeCell/Baker's Game, **61.0%** on Klondike, and **35.4%** on Spider:

![FreeCell and Klondike Rule-Lattice Phase Transitions](../research-lattice-transitions.png)

- **FreeCell vs. Baker's Game:** FreeCell (`alt`, `empty=any`) jumps from **1 cell** (`[8.8%, 24.9%]`) → **2 cells** (`[74.3%, 89.6%]`) → **3 cells** (`[95.3%, 99.6%]`), while fair-play win rates lag by one extra cell (`0.7% → 5.3% → 28.7% → 55.3%`). Building by suit instead of alternating color (Baker's Game) shifts the whole cliff right by 2 cells (`2` cells `[1.0%, 6.7%]` → `3` cells `[20.8%, 35.0%]` → `4` cells `[62.9%, 77.4%]`).
- **Klondike redeal limits (`Draw-3`, `alt`, `empty=king`):** Moving from **1 pass** (`[2.7%, 11.8%]`) to **3 passes** (`[54.7%, 83.3%]`) to **unlimited passes** (`[78.0%, 96.3%]`) drives a dramatic solvability jump, while fair-play only takes off with unlimited passes (`0.7% → 3.3% → 22.7%`).

### Tightened Confidence Intervals (20 Non-Solvitaire Presets)

To narrow the `N = 100` bounds on games not covered in Solvitaire's 10-game cross-verification suite, we ran `solvitaire_audit` (`--rng dealbreaker --relaxation`, `max_states = 500,000`; `300,000` for `russian`) across `N = 500–2,000` seeds:

| Preset | Deals (`N`) | Solved | Unsolvable | Unknown | Tightened 95% CI | Time |
|---|---:|---:|---:|---:|---|---:|
| `russian` | 2,000 | 163 | 1,837 | 0 | `[7.03%, 9.43%]` | 1.4s |
| `elevens` | 1,000 | 119 | 881 | 0 | `[10.04%, 14.05%]` | 0.1s |
| `nestor` | 1,000 | 125 | 875 | 0 | `[10.59%, 14.69%]` | 0.5s |
| `fortress` | 1,000 | 200 | 800 | 0 | `[17.64%, 22.59%]` | 0.1s |
| `aces-up` | 1,000 | 492 | 492 | 16 | `[46.11%, 53.89%]` | 12.9s |
| `klondike-vegas` | 1,000 | 615 | 318 | 67 | `[58.45%, 71.01%]` | 53.5s |
| `bakers-game` | 1,000 | 750 | 250 | 0 | `[72.22%, 77.58%]` | 1.9s |
| `raglan` | 1,000 | 796 | 193 | 11 | `[76.99%, 83.03%]` | 8.7s |
| `easthaven` | 1,000 | 823 | 166 | 11 | `[79.81%, 85.58%]` | 8.1s |
| `wasp` | 1,000 | 869 | 117 | 14 | `[84.67%, 90.15%]` | 4.8s |
| `monte-carlo` | 1,000 | 873 | 126 | 1 | `[85.09%, 89.31%]` | 1.6s |
| `seahaven-towers` | 1,000 | 898 | 99 | 3 | `[87.77%, 91.80%]` | 6.4s |
| `yukon` | 1,000 | 880 | 31 | 89 | `[85.84%, 97.81%]` | 40.1s |
| `scorpion` | 500 | 63 | 298 | 139 | `[9.97%, 44.76%]` | 49.3s |
| `pyramid` | 500 | 311 | 115 | 74 | `[57.87%, 80.47%]` | 162.5s |
| `calculation` | 500 | 341 | 0 | 159 | `[63.99%, 100.00%]` | 66.3s |
| `bisley` | 500 | 413 | 34 | 53 | `[79.03%, 95.09%]` | 39.7s |
| `gypsy` | 500 | 432 | 0 | 68 | `[83.12%, 100.00%]` | 44.0s |
| `spider-2suit` | 500 | 463 | 0 | 37 | `[89.97%, 100.00%]` | 62.0s |
| `bakers-dozen` | 500 | 470 | 0 | 30 | `[91.56%, 100.00%]` | 33.8s |

---

## 5. Reproducing These Results

All benchmark runners and plotting scripts live under `crates/dealbreaker/examples/` and `scripts/research/`:

```bash
# Phase 1: Hidden-card gap (Thoughtful vs. L0 / L1 / L2)
cargo run --release -p dealbreaker --features parallel --example info_gap_bench -- \
  --games klondike,klondike-draw3,canfield,easthaven,yukon,spider-1suit,pyramid,tripeaks \
  --seeds 1..=100 --solve-budget 300000 --pimc-samples 8 --pimc-budget 10000 \
  --policies l0,l1,l2 --out info_gap_100.json
python3 scripts/research/info_gap_report.py info_gap_100.json --chart info_gap_100.png

# Phase 3: 50-preset atlas & rule-lattice sweeps
cargo run --release -p dealbreaker --features parallel --example landscape_atlas -- \
  --seeds 1..=100 --max-states 150000 --ponr-samples 15 --out landscape_atlas.json
cargo run --release -p dealbreaker --features parallel --example lattice_sweep -- \
  --seeds 1..=150 --max-states 150000 --out lattice_sweep.json
python3 scripts/research/phase3_report.py \
  --atlas landscape_atlas.json --lattice lattice_sweep.json --out-dir charts/

# Phase 4: mt19937 audit + optional Draw-1 relaxation + optional external CSV diff
cargo run --release -p dealbreaker --features parallel --example solvitaire_audit -- \
  --game klondike-draw3 --rng mt19937 --seeds 1..=2000 --max-states 300000 \
  --relaxation --out audit_klondike_draw3.json
python3 scripts/research/audit_report.py audit_*.json --chart audit_cis.png
```
