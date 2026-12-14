#!/usr/bin/env python3
"""Conservative 95% Wilson score interval calculator for solitaire solvability studies.

Matches Blake & Gent (JAIR 2026) Section 8.1: timed-out / unknown deals are NEVER discarded.
Instead, the lower bound assumes all unknowns are losses (`wilson_lo(solved, n)`) and the
upper bound assumes all unknowns are wins (`wilson_hi(solved + unknown, n)`).
"""

import argparse
import math

Z_95 = 1.959963984540054


def wilson_ci(k: int, n: int, z: float = Z_95) -> tuple[float, float]:
    """Return `(lo, hi)` Wilson score interval for `k` successes in `n` trials."""
    if n <= 0:
        return (0.0, 1.0)
    p = k / n
    z2 = z * z
    denom = 1.0 + z2 / n
    center = (p + z2 / (2.0 * n)) / denom
    half = (z * math.sqrt(p * (1.0 - p) / n + z2 / (4.0 * n * n))) / denom
    return (max(0.0, center - half), min(1.0, center + half))


def conservative_winnability_ci(
    solved: int, unknown: int, n: int, z: float = Z_95
) -> tuple[float, float]:
    """Conservative interval `[wilson_lo(solved, n), wilson_hi(solved + unknown, n)]`."""
    lo, _ = wilson_ci(solved, n, z=z)
    _, hi = wilson_ci(solved + unknown, n, z=z)
    return (lo, hi)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("solved", type=int)
    ap.add_argument("unsolvable", type=int)
    ap.add_argument("unknown", type=int, nargs="?", default=0)
    args = ap.parse_args()
    n = args.solved + args.unsolvable + args.unknown
    lo, hi = conservative_winnability_ci(args.solved, args.unknown, n)
    print(f"N={n}: solved={args.solved} unsolvable={args.unsolvable} unknown={args.unknown}")
    print(f"Conservative 95% Wilson CI: [{lo * 100:.2f}%, {hi * 100:.2f}%] (width {(hi - lo) * 100:.2f} pp)")


if __name__ == "__main__":
    main()
