# Explanation

Background concepts, design trade-offs, and how Dealbreaker works under the hood.

- [Verdicts & Soundness](/explanation/verdicts-and-soundness) — what `solved`, `unsolvable`, and `gave-up` guarantee, and how differential tests prove soundness.
- [Hidden Cards & Fair Hints](/explanation/hidden-cards) — why `solve` sees face-down cards while `hint` samples unseen arrangements.
- [Difficulty Grading](/explanation/difficulty-grading) — how Dealbreaker grades solvable deals (relative per game) and overall game difficulty (absolute across games), while keeping unsolvable deals ungraded.
- [Winnability & Difficulty Table](/explanation/winnability-and-difficulty) — full 50-preset comparison of thoughtful 95% Wilson CIs, fair-play win rates, shortened solution lengths, and mistake sensitivity.
- [Engine & Search Architecture](/explanation/engine-and-search) — bit-table rules, journal undo, 128-bit canonical hashing, talon compression, and safe autoplay.
- [Scoring & Branch-and-Bound](/explanation/scoring-and-bounds) — how points games compute admissible upper bounds and prove optimal scores.
- [Benchmarks](/explanation/benchmarks) — FreeCell solver comparisons and 32,000 Microsoft FreeCell results.
- [Solvability Research & Cross-Verification](/explanation/research-findings) — imperfect-information gap benchmarks (L0/L1/L2), cyclic deadlock detection on Klondike (`SP ×, BP *`), and seed-for-seed verification against Solvitaire.
- [Stability & SemVer](/explanation/stability) — 2.x API and Rules JSON compatibility guarantees.
