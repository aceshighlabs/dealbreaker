# What We Learned by Playing Thousands of Solitaire Games

If you have ever played a game of solitaire and wondered *"Was I just bad at that, or was this deck literally impossible to win?"* — you are asking the exact question Dealbreaker's research suite was built to answer.

Alongside helping players with individual hands, Dealbreaker can deal and play thousands of games in minutes to study how solitaire really works. Our experiments build on Blake & Gent's landmark *Solvitaire* study (*"The Winnability of Klondike Solitaire and Many Other Patience Games"*, JAIR 2026) and expand it to real-world play, rule tweaks, and dozens of game families.

::: info A 30-second guide to the terms on this page
You don't need a math or card-game background to follow these results. Just keep four ideas in mind:

- **A "deal"** is one shuffled starting layout of the cards. Giving a deal a number (a **seed**, like deal `#1` through `#100`) just lets different computer players test the exact same shuffles.
- **X-ray vision ("Thoughtful" winnability)** asks: *If a player could see every face-down card from the start and never made a mistake, could this deal be won?* It measures the best-case upper limit.
- **Playing fair ("Fair-play" win rate)** asks: *How often does a computer player win when it plays by real rules — no peeking at hidden cards?*
- **Honest win-rate ranges (labeled "95% Wilson CI" in the charts)** account for two things: we tested a sample of deals rather than every possible shuffle, and some deals are so tangled that the computer hits its time limit and has to say **"unsure"**. Instead of throwing away those tough deals, we count every unsure deal as a *loss* for the low end of the range and as a *win* for the high end (plus a small statistical margin of error). **A narrow range means we are very sure of the true win rate; a wide range means too many deals timed out to pin it down yet.**
:::

---

## 1. Hidden Cards: Theory vs. Real Play

Most solitaire studies measure **X-ray vision** winnability — assuming the player can see every face-down card on the table. That tells you whether a deal is *theoretically* winnable, not how often a real player can actually win it.

To measure the gap between theory and real play, we dealt **the exact same 100 shuffles (`seeds 1..=100`)** across 8 popular games that have face-down cards. We compared the all-seeing X-ray solver (given up to `300,000` board positions to search per deal) against **three fair players that never peek**:

1. **Fast Lookahead (`L0 Heuristic`)** — Thinks a few moves ahead using only the cards it can currently see (checking `400` positions per turn). Fast, simple, and no guessing.
2. **Guess-and-Check (`L1 PIMC`)** — On every turn, imagines **8 random possibilities** for what the face-down cards might be, tries to solve each imagined board (up to `10,000` positions each), and picks the move that wins most often across those 8 guesses.
3. **Memory-Aware Guessing (`L2 Belief-PIMC`)** — Works just like the guessing player, with two human-like upgrades: it **remembers cards it already saw** while flipping through the leftover deck (the stock and waste piles), and when two moves look equally good, it prefers the one that flips over a new hidden card.

**How to read the chart:** For each game, the **blue bar** shows how often the deal can be won with X-ray vision (the black whisker at the top shows the honest win-rate range). The **orange, green, and red bars** show how often our three fair players actually won those same 100 deals without peeking.

![Imperfect-Information Gap across 8 hidden-card solitaire games](../research-info-gap.png)

| Game | Deals | Won (X-Ray) | Impossible | Unsure | Honest X-Ray Range | Fast (`L0`) | Guessing (`L1`) | Memory (`L2`) | Winnable Deals Won by `L2` |
|---|---:|---:|---:|---:|---|---:|---:|---:|---:|
| `klondike` *(classic Draw-1)* | 100 | 91 | 2 | 7 | `[83.8%, 99.4%]` | 34.0% | 38.0% | **53.0%** | **58.2%** (53 / 91) |
| `klondike-draw3` *(classic Draw-3)* | 100 | 83 | 8 | 9 | `[74.5%, 95.9%]` | 20.0% | 11.0% | **29.0%** | **34.9%** (29 / 83) |
| `canfield` | 100 | 88 | 10 | 2 | `[80.2%, 94.5%]` | 36.0% | 14.0% | **38.0%** | **43.2%** (38 / 88) |
| `easthaven` | 100 | 80 | 18 | 2 | `[71.1%, 88.3%]` | **53.0%** | 32.0% | 35.0% | 43.8% (35 / 80) |
| `yukon` | 100 | 87 | 4 | 9 | `[79.0%, 98.4%]` | **42.0%** | 32.0% | 30.0% | 34.5% (30 / 87) |
| `spider-1suit` *(1-Suit Spider)* | 100 | 99 | 0 | 1 | `[94.6%, 100.0%]` | 48.0% | 46.0% | **49.0%** | 48.5% (48 / 99) |
| `pyramid` | 100 | 57 | 23 | 20 | `[47.2%, 84.2%]` | 20.0% | 52.0% | **53.0%** | **93.0%** (53 / 57) |
| `tripeaks` | 100 | 98 | 0 | 2 | `[93.0%, 100.0%]` | **63.0%** | 47.0% | 47.0% | 48.0% (47 / 98) |

### What jumps out from these numbers

- **Paying attention to the deck pays off massively.** Simply remembering which cards you already saw while cycling through the deck boosts the guessing player from **`38%` → `53%`** in classic *Klondike* (flipping 1 card at a time), **`11%` → `29%`** in *Klondike Draw-3* (flipping 3 at a time), and **`14%` → `38%`** in *Canfield*.
- **Hidden cards barely hurt you in Pyramid.** In *Pyramid*, the memory-aware player won `53` out of `100` deals — capturing **`93.0%` (`53` of `57`)** of the deals that even an X-ray player could win.
- **Quick planning still beats shallow guessing in long-horizon games.** In *East Haven*, *Yukon*, and *TriPeaks*, the simple fast lookahead player (`L0`) actually outperformed the 8-guess players (`L1` and `L2`). Those games have deep chains of cause and effect where 8 random guesses aren't enough to see far ahead.

---

## 2. Cracking Solitaire's Hardest "Endless Loop" Variant

In Blake & Gent's *Solvitaire* study, one punishing twist on classic Klondike stumped their solver almost completely: **Klondike Draw-3 with any-suit stacking and no empty-column refills** (`klondike-deal-3-anysuitnospace`).

In plain English, here is what makes that rule set a nightmare for computers:
- You flip **3 cards at a time** from the leftover deck (and can only play the top card of each group).
- You can stack cards on top of each other **regardless of suit or color** (for example, any 6 onto any 7), which creates an enormous number of legal moves.
- Once a column on the table becomes empty, **you can never put another card in it**.

Because there are so many legal moves back and forth — even after the game is secretly lost — *Solvitaire* timed out on **97.48% of 1,000,000 deals**, leaving its honest win-rate range almost completely blank: somewhere between `2.38%` and `99.89%`.

Dealbreaker cracks this bottleneck using **three exact, zero-guesswork shortcuts**:

1. **Spotting "no-way-out" traps (cyclic deadlocks):** Dealbreaker automatically checks whether key cards are permanently trapping each other in a catch-22 — like locking your keys inside a car whose spare key is also in the trunk. The instant that happens, it stops searching and proves the deal is impossible.
2. **Skipping pointless detours:** Moving part of a stack only makes sense if it immediately lets you send a card to the goal piles (the foundations). Forcing that obvious follow-up cuts out huge branches of wasted shuffling.
3. **The "even on easy mode, you lose" shortcut (Draw-1 relaxation):** Flipping 1 card at a time (*Draw-1*) is strictly easier than flipping 3 at a time (*Draw-3*). If Dealbreaker quickly proves a deal is impossible even on Draw-1, it is mathematically guaranteed to be impossible on Draw-3 too — no need to search further.

Together, these three techniques let Dealbreaker settle **nearly 4 out of 5 deals in about 10 minutes on a laptop**:

| Metric | Solvitaire (1,000,000 deals) | Dealbreaker (5,000 deals, 10.4 min) |
|---|---:|---:|
| Won (Solved) | `24,068` (`2.41%`) | **`770` (`15.40%`)** |
| Proven Impossible | `1,134` (`0.11%`) | **`3,163` (`63.26%`)** |
| Timed Out (Unsure) | `974,798` (`97.48%`) | **`1,067` (`21.34%`)** |
| **Deals Settled (Won or Proven Impossible)** | `2.52%` | **`78.66%`** |
| **Honest Win-Rate Range (95% CI)** | `[2.38%, 99.89%]` *(97.5 points wide)* | **`[14.43%, 38.09%]`** *(23.7 points wide)* |
| Average Time per Deal | — | **`0.1245` seconds** |

On the **Draw-1** version of the same game (flipping 1 card at a time instead of 3, written `Klondike SP ×, BP *` in the chart below), Dealbreaker settles **83.50%** of `10,000` deals (`2,119` won, `6,231` proven impossible, `1,650` unsure; honest range `[20.40%, 38.64%]`) at **`0.073` seconds per deal** — and adds zero slowdown to open games like FreeCell.

---

## 3. Double-Checking Our Work Against Independent Research

Whenever a computer program claims *"this solitaire hand is impossible,"* it is fair to ask: **how do you know the solver doesn't have a bug?**

To verify our accuracy, we checked Dealbreaker directly against *Solvitaire*'s published, peer-reviewed results in two ways.

### Deal-for-deal audit: 10,000 Microsoft FreeCell hands

Microsoft FreeCell uses a famous numbered deck of deals (the same deal numbers people have played on Windows since the 1990s). We compared Dealbreaker against Solvitaire's published results (`freecell-first10k-solvitaire-5m-cormac-26Jun2024-smart.csv.gz`, `doi:10.6084/m9.figshare.8311070.v7`) on **the exact same first 10,000 FreeCell deals (`seeds 1..=10,000`)**:

| Metric | Solvitaire (`smart`) | Dealbreaker (`v2.0.0`) |
|---|---:|---:|
| Deals compared | `10,000` | `10,000` |
| Solved | `10,000` (`100.00%`) | `10,000` (`100.00%`) |
| **Disagreements** | — | **`0` out of `10,000`** |
| Total time | `1,541.55 s` (~25.7 min; `0.1542 s/deal`) | **`30.9 s`** (~half a min; **`0.0031 s/deal`**) |

Not a single disagreement across 10,000 deals — and Dealbreaker finished about **50 times faster**.

### Cross-checking 10 games (23,000 matching shuffles)

Next, we matched *Solvitaire*'s exact digital card shuffler (a standard random number generator called `mt19937`, verified against its official 10,000th test output `4123659995`) so both solvers would evaluate identically shuffled decks across 10 overlapping games.

**How to read the chart:** Each blue bar shows Dealbreaker's honest X-ray win-rate range for a game, and the black dot marks the share of deals actually solved (the rest of the bar stretches out to cover deals that timed out). The chart includes 12 games (`28,000` deals total); the table underneath compares the 10 games that directly overlap with Solvitaire.

![Phase 4 mt19937 Cross-Verification & Open-CI Suite](../research-mt19937-cis.png)

| Game *(Solvitaire / Dealbreaker)* | Solvitaire Range *(Deals Tested)* | Dealbreaker Range *(Deals Tested)* | Do They Agree? |
|---|---|---|---|
| `free-cell` / `freecell` | `[99.9987%, 99.9991%]` *(10M)* | `[99.81%, 100.00%]` *(2k)* | Yes — exact overlap |
| `klondike-deal-1` / `klondike` | `[90.36%, 90.59%]` *(1M)* | `[86.45%, 97.57%]` *(2k)* | Yes — exact overlap |
| `klondike` / `klondike-draw3` | `[81.86%, 82.03%]` *(1M)* | `[76.59%, 89.87%]` *(2k)* | Yes — exact overlap |
| `beleaguered-castle` | `[68.07%, 68.27%]` *(2M)* | `[58.95%, 71.98%]` *(1k)* | Yes — exact overlap |
| `king-albert` | `[68.45%, 68.63%]` *(2M)* | `[60.77%, 73.82%]` *(1k)* | Yes — exact overlap |
| `streets-and-alleys` | `[51.00%, 51.37%]` *(2M)* | `[37.11%, 57.07%]` *(1k)* | Yes — exact overlap |
| `black-hole` | `[86.92%, 86.97%]` *(10M)* | `[57.28%, 88.31%]` *(2k)* | Yes — exact overlap |
| `golf` | `[45.08%, 45.14%]` *(10M)* | `[18.58%, 88.21%]` *(5k)* | Yes — exact overlap |
| `klondike-deal-3-anysuitnospace` | `[2.38%, 99.89%]` *(1M)* | **`[14.43%, 38.09%]`** *(5k)* | **Dealbreaker is 4.1× narrower** |
| `canfield` | `[71.21%, 71.28%]` *(10M)* | `[82.43%, 89.92%]` *(2k)* | Intentional rule difference *(Draw-3 vs. Draw-1 / reserve rules)* |

Every single game with matching rules overlaps cleanly with Solvitaire's million-deal benchmarks. The only gap (`canfield`) is expected because Dealbreaker's built-in *Canfield* preset flips 1 card at a time instead of 3.

---

## 4. Mapping All 50 Games: Winnable, Playable, and Rule Cliffs

Dealbreaker comes with **50 built-in solitaire games** covering styles that earlier solvers never modeled — including games with limited passes through the deck, pair-matching games, two-deck games, games that reshuffle leftover cards, and points-scoring games.

We ran all 50 games across **200 identical deals (`seeds 1..=200`, up to `300,000` positions per deal)** — the entire sweep finished in **12 minutes 9 seconds**.

### All 50 games at a glance

**How to read the chart:** This shows all 48 win-or-lose games ranked from easiest to win in theory (top) to hardest (bottom).
- Each **colored bar** is the honest X-ray win-rate range, color-coded by game family (Klondike, FreeCell, Spider, etc.).
- Each **black diamond** shows how often our fast, non-peeking player (`L0`) actually won without cheating.
- When a diamond sits **close to its bar**, a fair player can win almost as often as theory allows. When a diamond sits **far to the left**, the game is theoretically winnable but brutally unforgiving in real play.

![Full-Taxonomy Winnability Atlas across 48 win/loss presets](../research-taxonomy-atlas.png)

The other **2 built-in games** are scored for points rather than win/loss (like trying to build the highest-scoring poker or cribbage hands on a 5×5 grid). Across 200 deals, the best achievable scores were:
- **`poker-squares`:** average **`192.3`** points, typical (median) **`182.5`**, range **`[127, 325]`**.
- **`cribbage-squares`:** average **`72.9`** points, typical (median) **`72.0`**, range **`[52, 103]`**.

*(Want the full searchable table for all 50 games? See the [Winnability & Difficulty Table](/explanation/winnability-and-difficulty).)*

### Why "winnable" doesn't mean "easy"

Knowing that a game is "95% winnable" barely tells you how it *feels* to play. A game can be theoretically winnable almost every time yet still punish a single early mistake.

To separate "easy to win" from "winnable on paper, brutal in practice," we compared four traits for every game: X-ray winnability, fair-play win rate, how many moves a clean win takes (`shorten = true`), and the **point of no return** — how early into a losing game a player typically makes their first fatal mistake.

**How to read the chart:**
- **Left to right:** How often the game is winnable with X-ray vision.
- **Bottom to top:** How often our fair player (`L0`) actually wins without peeking.
- **Bubble size:** How many moves a winning game typically takes (bigger bubbles = longer games).
- **Dashed diagonal line:** The "no gap" line. Games near the line feel as winnable as their theory suggests; games clustered in the **bottom-right corner** are "trap games" — almost always winnable in theory, yet very hard to pull off in real play.

![2D Solvability x Playability Landscape](../research-2d-landscape.png)

Three clear personalities emerge:

- **Same theoretical odds, totally different feel:** `freecell` (`100%` winnable), `la-belle-lucie` (`99%`), `montana` (`100%`), and `spider-2suit` (`93%`) can all be won almost every time with X-ray vision — yet fair-play win rates plunge from **`52.5%` → `22%` → `21%` → `6.5%`**.
- **Late slips vs. instant traps:** In classic `klondike` (typical fatal mistake at move **113**) and `spider-1suit` (move **150**), you can play for a long time before one bad decision sinks you. In `klondike-draw3` (move **23**), `klondike-vegas` (move **19**), `bakers-game` (move **3**), and 4-suit `spider` (move **4**), a single wrong move right out of the gate can quietly doom the entire deal!
- **Luck of the draw — rare wins, forgiving play:** Games like `elevens` (`11.5%` winnable, **`100%`** of winnable deals won fairly) and `russian` (`7.5%` winnable, **`93.3%`** won fairly) rarely deal a winnable hand. You lose mostly because the shuffle was doomed — but whenever the deck *does* give you a chance, you almost always win.

### How one tiny rule change can make or break a game

Have you ever wondered why *FreeCell* has **4** temporary parking spots (free cells) instead of 2 or 3, or why *Klondike* changes so drastically when you limit how many times you can flip through the deck?

To see how sensitive solitaire is to small rule tweaks, we tested **72 rule combinations across 150 identical deals (`10,800` games total) in just 2 minutes 12 seconds**.

We were able to run so many tests so fast thanks to a common-sense logic shortcut (called **rule monotonicity**):
- If a deal is **winnable under harder rules** (say, with only 2 free cells), it is automatically winnable under easier rules (3 or 4 free cells) — no need to test the easier ones!
- If a deal is **impossible under easier rules**, it is automatically impossible under harder rules — no need to test the harder ones!

That simple deduction safely skipped **58.4%** of solves on FreeCell/Baker's Game, **61.0%** on Klondike, and **35.4%** on Spider without guessing a single answer.

**How to read the chart:** Each line shows how X-ray winnability climbs as you loosen one rule.
- **Left panel (FreeCell vs. Baker's Game):** Moving left to right adds temporary parking spots (`0` to `4` free cells). Solid lines allow stacking alternating colors (red on black, like FreeCell); dashed lines require matching the exact suit (like Baker's Game). Colors show what is allowed in empty columns (`green = any card`, `blue = Kings only`, `red = nothing`).
- **Right panel (Klondike):** Moving left to right allows more passes through the leftover deck (`1 pass`, `3 passes`, or `unlimited`). Solid lines flip 1 card at a time (`Draw 1`); dashed lines flip 3 at a time (`Draw 3`).

![FreeCell and Klondike Rule-Lattice Phase Transitions](../research-lattice-transitions.png)

Look how sharply the difficulty drops off a cliff:

- **The "magic number" of parking spots in FreeCell:** Under standard FreeCell rules (red-on-black stacking, any card in an empty column), giving the player **1 free cell** yields only `[8.8%, 24.9%]` winnable deals. Add a **2nd free cell** and winnability explodes to `[74.3%, 89.6%]`; a **3rd** pushes it to `[95.3%, 99.6%]`. Real fair-play win rates lag by about one extra cell (`0.7% → 5.3% → 28.7% → 55.3%`) — which helps explain why classic FreeCell settled on **4 cells** to feel fun and winnable for humans!
- **One stricter stacking rule costs two full parking spots:** Changing just one rule — forcing cards to stack by **matching suit** instead of alternating colors (which turns *FreeCell* into *Baker's Game*) — shifts the entire cliff two spaces to the right: **2 cells** (`[1.0%, 6.7%]`) → **3 cells** (`[20.8%, 35.0%]`) → **4 cells** (`[62.9%, 77.4%]`).
- **Pass limits in Klondike Draw-3:** Under classic Draw-3 rules (red-on-black, Kings only in empty columns), going from **1 pass** through the deck (`[2.7%, 11.8%]`) to **3 passes** (`[54.7%, 83.3%]`) to **unlimited passes** (`[78.0%, 96.3%]`) transforms the game. Yet fair-play win rates barely budge until passes are unlimited (`0.7% → 3.3% → 22.7%`).

### Sharper win-rate estimates for 20 more games

Testing `100` deals is great for a quick overview, but with a small sample, honest win-rate ranges stay fairly wide. To narrow those ranges on **20 built-in games** that weren't part of *Solvitaire*'s 10-game comparison, we scaled up to **`500`–`2,000` deals per game** with a larger search budget (`500,000` positions per deal, or `300,000` for `russian`, using `solvitaire_audit --rng dealbreaker --relaxation`):

| Game | Deals Tested | Won (X-Ray) | Impossible | Unsure | Tightened Honest Range (95% CI) | Total Time |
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

Notice how cleanly games like `russian` (`[7.03%, 9.43%]`), `bakers-game` (`[72.22%, 77.58%]`), and `monte-carlo` (`[85.09%, 89.31%]`) are pinned down to within a few percentage points — while deep, branching games like `calculation` and `scorpion` still have wider ranges because many deals hit the search limit.

---

## 5. Want to Run These Experiments Yourself?

Every benchmark, chart, and table on this page is open-source and reproducible. The benchmark runners and plotting scripts live under `crates/dealbreaker/examples/` and `scripts/research/`:

```bash
# Section 1: Hidden-card gap (X-ray solver vs. L0 / L1 / L2 fair players)
cargo run --release -p dealbreaker --features parallel --example info_gap_bench -- \
  --games klondike,klondike-draw3,canfield,easthaven,yukon,spider-1suit,pyramid,tripeaks \
  --seeds 1..=100 --solve-budget 300000 --pimc-samples 8 --pimc-budget 10000 \
  --policies l0,l1,l2 --out info_gap_100.json
python3 scripts/research/info_gap_report.py info_gap_100.json --chart info_gap_100.png

# Section 4: 50-game atlas & rule-tweak cliff sweeps
cargo run --release -p dealbreaker --features parallel --example landscape_atlas -- \
  --seeds 1..=200 --max-states 300000 --ponr-samples 15 --out landscape_atlas.json
cargo run --release -p dealbreaker --features parallel --example lattice_sweep -- \
  --seeds 1..=150 --max-states 150000 --out lattice_sweep.json
python3 scripts/research/phase3_report.py \
  --atlas landscape_atlas.json --lattice lattice_sweep.json --out-dir charts/

# Sections 2 & 3: mt19937 cross-verification + Draw-1 relaxation + optional CSV diff
cargo run --release -p dealbreaker --features parallel --example solvitaire_audit -- \
  --game klondike-draw3 --rng mt19937 --seeds 1..=2000 --max-states 300000 \
  --relaxation --out audit_klondike_draw3.json
python3 scripts/research/audit_report.py audit_*.json --chart audit_cis.png
```
