# Winnability & Difficulty Table (All 50 Presets)

How often can each solitaire game be won in theory, how often does a fair player actually win without peeking, and how forgiving is a typical deal? This table compares all 50 built-in Dealbreaker presets on the exact same 100 deals (`seeds 1..=100`).

### How to Read This Table

- **Thoughtful 95% CI:** How often the deal can be won by a solver that sees face-down cards (`max_states = 150,000`). Timeouts (`unknown`) are never discarded — they widen the interval so the true rate is honestly bounded.
- **Fair-Play (L0):** How often a fast, non-peeking heuristic player (`FairPlayPolicy::Heuristic`) wins the same 100 deals.
- **Capture %:** Out of the deals that *can* be won in theory, how many the non-peeking player actually wins.
- **Difficulty:** Overall playability tier from Fair-Play win rate — **Easy** (`>= 45%`), **Medium** (`15%–44%`), **Hard** (`< 15%`). See [Difficulty Grading](/explanation/difficulty-grading) for how individual deals are graded.
- **Median Steps:** Typical winning solution length after removing redundant moves (`shorten = true`).
- **Median Blunder Step:** On losing playouts, how far into the game the first fatal mistake happens (`last_winnable`). Small numbers mean early traps; large numbers mean mistakes usually happen late.

## Win / Loss Presets (48 Games)

| Preset | Family | Difficulty | Thoughtful 95% CI | Fair-Play (L0) | Capture % | Median Steps | Median Blunder Step |
|---|---|---|---:|---:|---:|---:|---:|
| `grandfathers-clock` | Open Builders & Fans | **Easy** | `[93.0%, 99.4%]` | 95% | 97% | 50 | 10 |
| `cruel` | Redeal, Gaps & Builders | **Easy** | `[90.2%, 99.8%]` | 81% | 84% | 75 | 32 |
| `monte-carlo` | Removal & Pairing | **Easy** | `[83.8%, 95.2%]` | 81% | 89% | 35 | 3 |
| `wasp` | Spider & Scorpion | **Easy** | `[74.5%, 93.0%]` | 78% | 94% | 61 | 4 |
| `penguin` | FreeCell | **Easy** | `[96.3%, 100.0%]` | 64% | 64% | 86 | 8 |
| `tripeaks` | Removal & Pairing | **Easy** | `[93.0%, 100.0%]` | 63% | 64% | 47 | 16 |
| `klondike-jokers` | Klondike | **Easy** | `[96.3%, 100.0%]` | 61% | 61% | 199 | 150 |
| `eight-off` | FreeCell | **Easy** | `[96.3%, 100.0%]` | 58% | 58% | 88 | 13 |
| `simple-simon` | Spider & Scorpion | **Easy** | `[83.8%, 95.2%]` | 57% | 63% | 103 | 8 |
| `freecell` | FreeCell | **Easy** | `[96.3%, 100.0%]` | 55% | 55% | 102 | 10 |
| `easthaven` | Klondike | **Easy** | `[70.0%, 89.1%]` | 53% | 67% | 97 | 18 |
| `spider-1suit` | Spider & Scorpion | **Easy** | `[90.2%, 100.0%]` | 48% | 50% | 124 | 150 |
| `bisley` | Open Builders & Fans | **Easy** | `[74.5%, 98.4%]` | 48% | 58% | 64 | 4 |
| `whitehead` | Klondike | **Easy** | `[87.5%, 97.8%]` | 46% | 49% | 117 | 23 |
| `yukon` | Yukon | **Medium** | `[77.9%, 98.4%]` | 42% | 48% | 92 | 10 |
| `seahaven-towers` | FreeCell | **Medium** | `[81.4%, 95.2%]` | 37% | 42% | 85 | 5 |
| `canfield` | Canfield | **Medium** | `[77.9%, 94.5%]` | 36% | 42% | 213 | 31 |
| `klondike` | Klondike | **Medium** | `[81.4%, 99.4%]` | 34% | 38% | 147 | 113 |
| `bakers-game` | FreeCell | **Medium** | `[59.4%, 77.2%]` | 28% | 41% | 92 | 3 |
| `bakers-dozen` | Open Builders & Fans | **Medium** | `[83.8%, 100.0%]` | 26% | 27% | 79 | 19 |
| `montana` | Redeal, Gaps & Builders | **Medium** | `[94.6%, 100.0%]` | 20% | 20% | 119 | 64 |
| `klondike-draw3` | Klondike | **Medium** | `[73.3%, 95.2%]` | 20% | 24% | 149 | 21 |
| `pyramid` | Removal & Pairing | **Medium** | `[47.2%, 91.5%]` | 20% | 35% | 62 | 17 |
| `la-belle-lucie` | Redeal, Gaps & Builders | **Medium** | `[96.3%, 100.0%]` | 17% | 17% | 68 | 15 |
| `raglan` | Klondike | **Hard** | `[68.9%, 89.9%]` | 14% | 18% | 102 | 6 |
| `elevens` | Removal & Pairing | **Hard** | `[8.5%, 22.1%]` | 14% | 100% | 24 | — |
| `calculation` | Redeal, Gaps & Builders | **Hard** | `[58.3%, 100.0%]` | 13% | 19% | 124 | 29 |
| `fortress` | Open Builders & Fans | **Hard** | `[10.9%, 25.5%]` | 13% | 76% | 110 | 4 |
| `gypsy` | Forty Thieves | **Hard** | `[80.2%, 100.0%]` | 12% | 14% | 192 | 110 |
| `scorpion` | Spider & Scorpion | **Hard** | `[8.5%, 63.4%]` | 12% | 86% | 54 | 9 |
| `russian` | Yukon | **Hard** | `[7.0%, 19.8%]` | 11% | 92% | 83 | 4 |
| `aces-up` | Removal & Pairing | **Hard** | `[35.6%, 70.9%]` | 10% | 22% | 73 | 47 |
| `king-albert` | Klondike | **Hard** | `[44.3%, 77.2%]` | 8% | 15% | 113 | 4 |
| `beleaguered-castle` | Open Builders & Fans | **Hard** | `[45.2%, 74.5%]` | 7% | 13% | 110 | 10 |
| `spider-2suit` | Spider & Scorpion | **Hard** | `[81.4%, 100.0%]` | 6% | 7% | 155 | 83 |
| `nestor` | Removal & Pairing | **Hard** | `[7.0%, 19.8%]` | 6% | 50% | 26 | 4 |
| `flower-garden` | Open Builders & Fans | **Hard** | `[34.7%, 97.8%]` | 5% | 11% | 102 | 6 |
| `klondike-vegas` | Klondike | **Hard** | `[50.2%, 81.6%]` | 3% | 5% | 107 | 18 |
| `black-hole` | Removal & Pairing | **Hard** | `[50.2%, 92.2%]` | 2% | 3% | 51 | 8 |
| `streets-and-alleys` | Open Builders & Fans | **Hard** | `[20.1%, 59.6%]` | 2% | 7% | 126 | 4 |
| `forty-thieves` | Forty Thieves | **Hard** | `[21.9%, 100.0%]` | 1% | 3% | 246 | 105 |
| `sir-tommy` | Redeal, Gaps & Builders | **Hard** | `[15.8%, 100.0%]` | 1% | 4% | 138 | 17 |
| `spiderette` | Spider & Scorpion | **Hard** | `[66.8%, 99.4%]` | 0% | 0% | 127 | 8 |
| `little-spider` | Open Builders & Fans | **Hard** | `[29.1%, 100.0%]` | 0% | 0% | 622 | 141 |
| `spider` | Spider & Scorpion | **Hard** | `[21.0%, 100.0%]` | 0% | 0% | 213 | 2 |
| `gaps-single-deal` | Redeal, Gaps & Builders | **Hard** | `[12.5%, 99.4%]` | 0% | 0% | 100 | 13 |
| `accordion` | Removal & Pairing | **Hard** | `[7.8%, 100.0%]` | 0% | 0% | 102 | 26 |
| `golf` | Removal & Pairing | **Hard** | `[14.2%, 93.0%]` | 0% | 0% | 50 | 19 |

## Scored Presets (2 Games)

Scored games maximize points rather than binary win/loss (`maximize`, `seeds 1..=100`, `max_states = 150,000`):

| Preset | Deals | Mean Optimal Score | Median Optimal Score | Range (`[min, max]`) |
|---|---:|---:|---:|---:|
| `poker-squares` | 100 | 190.2 | 183 | `[127, 325]` |
| `cribbage-squares` | 100 | 71.4 | 72 | `[52, 101]` |

## Reproducing This Table

```bash
cargo run --release -p dealbreaker --features parallel --example landscape_atlas -- \
  --seeds 1..=100 --max-states 150000 --ponr-samples 15 --out landscape_atlas.json
```

For charts, memory-aware fair-play benchmarks (L1/L2), rule-tweak cliffs, tightened `N = 500–2,000` confidence intervals, and cross-verification against Solvitaire, see [Solvability Research & Cross-Verification](/explanation/research-findings).
