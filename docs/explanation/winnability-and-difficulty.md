# Winnability & Difficulty Table (All 50 Presets)

How often can each solitaire game be won in theory, how often does a fair player actually win without peeking, and how forgiving is a typical deal? This table compares all 50 built-in Dealbreaker presets on the exact same 200 deals (`seeds 1..=200`).

### How to Read This Table

- **Thoughtful 95% CI:** How often the deal can be won by a solver that sees face-down cards (`max_states = 300,000`). Timeouts (`unknown`) are never discarded — they widen the interval so the true rate is honestly bounded.
- **Fair-Play (L0):** How often a fast, non-peeking heuristic player (`FairPlayPolicy::Heuristic`) wins the same 200 deals.
- **Capture %:** Out of the deals that *can* be won in theory, how many the non-peeking player actually wins.
- **Difficulty:** Overall playability tier from Fair-Play win rate — **Easy** (`>= 45%`), **Medium** (`15%–44%`), **Hard** (`< 15%`). See [Difficulty Grading](/explanation/difficulty-grading) for how individual deals are graded.
- **Median Steps:** Typical winning solution length after removing redundant moves (`shorten = true`).
- **Median Blunder Step:** On losing playouts, how far into the game the first fatal mistake happens (`last_winnable`). Small numbers mean early traps; large numbers mean mistakes usually happen late.

## Win / Loss Presets (48 Games)

| Preset | Family | Difficulty | Thoughtful 95% CI | Fair-Play (L0) | Capture % | Median Steps | Median Blunder Step |
|---|---|---|---:|---:|---:|---:|---:|
| `little-spider` | Open Builders & Fans | **Easy** | `[98.1%, 100.0%]` | 97.5% | 98% | 130 | 150 |
| `grandfathers-clock` | Open Builders & Fans | **Easy** | `[95.7%, 99.5%]` | 96% | 97% | 54 | 3 |
| `cruel` | Redeal, Gaps & Builders | **Easy** | `[93.6%, 99.5%]` | 83.5% | 86% | 75 | 32 |
| `wasp` | Spider & Scorpion | **Easy** | `[81.1%, 93.0%]` | 79.5% | 92% | 61 | 8 |
| `monte-carlo` | Removal & Pairing | **Easy** | `[82.8%, 91.8%]` | 76.5% | 87% | 35 | 5 |
| `penguin` | FreeCell | **Easy** | `[98.1%, 100.0%]` | 63% | 63% | 87 | 8 |
| `tripeaks` | Removal & Pairing | **Easy** | `[94.3%, 99.9%]` | 61.5% | 63% | 48 | 14 |
| `klondike-jokers` | Klondike | **Easy** | `[98.1%, 100.0%]` | 61% | 61% | 200 | 150 |
| `simple-simon` | Spider & Scorpion | **Easy** | `[88.0%, 96.2%]` | 57.5% | 62% | 100 | 8 |
| `eight-off` | FreeCell | **Easy** | `[98.1%, 100.0%]` | 57% | 57% | 88 | 13 |
| `easthaven` | Klondike | **Easy** | `[78.3%, 90.1%]` | 54.5% | 65% | 98 | 19 |
| `freecell` | FreeCell | **Easy** | `[98.1%, 100.0%]` | 52.5% | 52% | 104 | 10 |
| `spider-1suit` | Spider & Scorpion | **Easy** | `[95.7%, 100.0%]` | 48.5% | 49% | 124 | 150 |
| `bisley` | Open Builders & Fans | **Easy** | `[75.5%, 95.0%]` | 48.5% | 60% | 63 | 4 |
| `whitehead` | Klondike | **Medium** | `[86.8%, 95.4%]` | 44% | 48% | 117 | 27 |
| `canfield` | Canfield | **Medium** | `[80.0%, 93.0%]` | 41.5% | 49% | 210 | 30 |
| `yukon` | Yukon | **Medium** | `[81.6%, 98.0%]` | 41% | 47% | 92 | 10 |
| `seahaven-towers` | FreeCell | **Medium** | `[81.6%, 92.6%]` | 39% | 44% | 85 | 6 |
| `klondike` | Klondike | **Medium** | `[86.8%, 99.2%]` | 35% | 38% | 144 | 113 |
| `bakers-game` | FreeCell | **Medium** | `[64.4%, 76.8%]` | 28% | 39% | 92 | 3 |
| `bakers-dozen` | Open Builders & Fans | **Medium** | `[92.3%, 100.0%]` | 27.5% | 29% | 81 | 25 |
| `pyramid` | Removal & Pairing | **Medium** | `[52.6%, 84.5%]` | 23.5% | 39% | 63 | 17 |
| `klondike-draw3` | Klondike | **Medium** | `[77.7%, 94.2%]` | 22.5% | 27% | 149 | 22 |
| `la-belle-lucie` | Redeal, Gaps & Builders | **Medium** | `[96.4%, 100.0%]` | 22% | 22% | 71 | 22 |
| `montana` | Redeal, Gaps & Builders | **Medium** | `[98.1%, 100.0%]` | 21% | 21% | 120 | 64 |
| `raglan` | Klondike | **Medium** | `[72.8%, 87.6%]` | 20% | 25% | 106 | 5 |
| `sir-tommy` | Redeal, Gaps & Builders | **Hard** | `[63.8%, 100.0%]` | 14% | 20% | 140 | 8 |
| `fortress` | Open Builders & Fans | **Hard** | `[11.6%, 21.7%]` | 13.5% | 84% | 114 | 5 |
| `beleaguered-castle` | Open Builders & Fans | **Hard** | `[59.2%, 76.4%]` | 12.5% | 19% | 114 | 6 |
| `gypsy` | Forty Thieves | **Hard** | `[80.5%, 100.0%]` | 11.5% | 13% | 192 | 130 |
| `elevens` | Removal & Pairing | **Hard** | `[7.8%, 16.7%]` | 11.5% | 100% | 24 | — |
| `scorpion` | Spider & Scorpion | **Hard** | `[9.4%, 38.8%]` | 10% | 74% | 55 | 10 |
| `aces-up` | Removal & Pairing | **Hard** | `[39.7%, 59.8%]` | 9.5% | 20% | 73 | 48 |
| `calculation` | Redeal, Gaps & Builders | **Hard** | `[62.8%, 100.0%]` | 9% | 13% | 124 | 25 |
| `black-hole` | Removal & Pairing | **Hard** | `[69.1%, 90.6%]` | 8.5% | 11% | 51 | 4 |
| `flower-garden` | Open Builders & Fans | **Hard** | `[53.1%, 97.3%]` | 8.5% | 14% | 103 | 5 |
| `russian` | Yukon | **Hard** | `[4.6%, 12.0%]` | 7% | 93% | 83 | 4 |
| `spider-2suit` | Spider & Scorpion | **Hard** | `[88.6%, 100.0%]` | 6.5% | 7% | 155 | 150 |
| `king-albert` | Klondike | **Hard** | `[52.1%, 74.1%]` | 6.5% | 11% | 118 | 4 |
| `nestor` | Removal & Pairing | **Hard** | `[9.9%, 19.5%]` | 5% | 36% | 26 | 4 |
| `streets-and-alleys` | Open Builders & Fans | **Hard** | `[36.3%, 60.8%]` | 4% | 9% | 130 | 5 |
| `klondike-vegas` | Klondike | **Hard** | `[54.6%, 77.3%]` | 2.5% | 4% | 106 | 18 |
| `golf` | Removal & Pairing | **Hard** | `[23.6%, 59.3%]` | 1.5% | 5% | 50 | 12 |
| `spiderette` | Spider & Scorpion | **Hard** | `[76.1%, 99.5%]` | 0.5% | 1% | 130 | 20 |
| `forty-thieves` | Forty Thieves | **Hard** | `[26.4%, 100.0%]` | 0.5% | 2% | 246 | 139 |
| `spider` | Spider & Scorpion | **Hard** | `[32.0%, 100.0%]` | 0% | 0% | 221 | 4 |
| `gaps-single-deal` | Redeal, Gaps & Builders | **Hard** | `[16.4%, 99.5%]` | 0% | 0% | 97 | 7 |
| `accordion` | Removal & Pairing | **Hard** | `[12.0%, 100.0%]` | 0% | 0% | 102 | 13 |

## Scored Presets (2 Games)

Scored games maximize points rather than binary win/loss (`maximize`, `seeds 1..=200`, `max_states = 300,000`):

| Preset | Deals | Mean Optimal Score | Median Optimal Score | Range (`[min, max]`) |
|---|---:|---:|---:|---:|
| `poker-squares` | 200 | 192.3 | 182.5 | `[127, 325]` |
| `cribbage-squares` | 200 | 72.9 | 72 | `[52, 103]` |

## Reproducing This Table

```bash
cargo run --release -p dealbreaker --features parallel --example landscape_atlas -- \
  --seeds 1..=200 --max-states 300000 --ponr-samples 15 --out landscape_atlas.json
```

For charts, memory-aware fair-play benchmarks (L1/L2), rule-tweak cliffs, tightened `N = 500–2,000` confidence intervals, and cross-verification against Solvitaire, see [Solvability Research & Cross-Verification](/explanation/research-findings).
