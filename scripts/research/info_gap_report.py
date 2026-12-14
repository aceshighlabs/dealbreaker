#!/usr/bin/env python3
"""Render Markdown summary table and optional chart from info_gap_bench JSON output."""

import argparse
import json
import math
from pathlib import Path


def wilson_95(k: int, n: int) -> tuple[float, float]:
    if n == 0:
        return (0.0, 1.0)
    z = 1.959963984540054
    p = k / n
    z2 = z * z
    denom = 1.0 + z2 / n
    center = (p + z2 / (2.0 * n)) / denom
    half = (z * math.sqrt(p * (1.0 - p) / n + z2 / (4.0 * n * n))) / denom
    return (max(0.0, center - half), min(1.0, center + half))


def fmt_pct(x: float) -> str:
    return f"{x * 100.0:.1f}%"


def fmt_ci(lo: float, hi: float) -> str:
    return f"[{lo * 100.0:.1f}%, {hi * 100.0:.1f}%]"


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("input", type=Path, help="Path to info_gap_bench JSON output")
    ap.add_argument("--chart", type=Path, default=None, help="Optional PNG chart output path")
    args = ap.parse_args()

    data = json.loads(args.input.read_text())
    games = data["games"]
    print(
        f"# Imperfect-Information Gap Benchmark "
        f"(seeds {data['seed_start']}..={data['seed_end']}, "
        f"solve={data['solve_max_states']}, pimc={data['pimc_samples']}x{data['pimc_max_states']})\n"
    )
    print(
        "| Game | Deals | Thoughtful 95% CI | Unknown | L0 Heuristic | L1 PIMC | L2 Belief-PIMC | L2 Capture % |"
    )
    print(
        "|---|---:|---|---:|---:|---:|---:|---:|"
    )
    for g in games:
        n = g["deals"]
        tw = g["thoughtful_winnability"]
        unk = g["unknown"]
        def fmt_pol(key: str) -> str:
            p = g.get(key)
            if not p:
                return "-"
            return f"{fmt_pct(p['wins'] / p['total'])} ({p['wins']}/{p['total']})"

        l2_cap = "-"
        if g.get("l2") and g["l2"].get("conditional_capture"):
            p = g["l2"]
            l2_cap = f"{fmt_pct(p['wins_on_solvable'] / p['solvable_total'])} ({p['wins_on_solvable']}/{p['solvable_total']})"

        print(
            f"| {g['game']} | {n} | {fmt_ci(tw['lo'], tw['hi'])} | {unk} | "
            f"{fmt_pol('l0')} | {fmt_pol('l1')} | {fmt_pol('l2')} | {l2_cap} |"
        )

    if args.chart is not None:
        import matplotlib.pyplot as plt

        names = [g["game"] for g in games]
        x = list(range(len(names)))
        width = 0.2

        fig, ax = plt.subplots(figsize=(11, 5.5))
        th_mid = [
            0.5 * (g["thoughtful_winnability"]["lo"] + g["thoughtful_winnability"]["hi"]) * 100.0
            for g in games
        ]
        th_err = [
            0.5 * (g["thoughtful_winnability"]["hi"] - g["thoughtful_winnability"]["lo"]) * 100.0
            for g in games
        ]
        ax.bar([i - 1.5 * width for i in x], th_mid, width, yerr=th_err, capsize=3, label="Thoughtful (95% CI)")

        for offset, key, label in [
            (-0.5 * width, "l0", "L0 Heuristic"),
            (0.5 * width, "l1", "L1 PIMC"),
            (1.5 * width, "l2", "L2 Belief-PIMC"),
        ]:
            if any(g.get(key) for g in games):
                vals = [
                    (g[key]["wins"] / g[key]["total"] * 100.0) if g.get(key) else 0.0
                    for g in games
                ]
                ax.bar([i + offset for i in x], vals, width, label=label)

        ax.set_xticks(x)
        ax.set_xticklabels(names, rotation=30, ha="right")
        ax.set_ylabel("Win Rate (%)")
        ax.set_ylim(0, 105)
        ax.set_title(
            f"Imperfect-Information Gap (seeds {data['seed_start']}..={data['seed_end']})"
        )
        ax.legend()
        ax.grid(axis="y", alpha=0.3)
        fig.tight_layout()
        fig.savefig(args.chart, dpi=150)
        print(f"\nSaved chart to {args.chart}")


if __name__ == "__main__":
    main()
