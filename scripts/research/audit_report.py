#!/usr/bin/env python3
"""Aggregate solvitaire_audit JSON reports into Markdown tables and an optional CI chart."""

import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from wilson import conservative_winnability_ci


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("inputs", nargs="+", type=Path, help="One or more solvitaire_audit JSON files")
    ap.add_argument("--chart", type=Path, default=None, help="Optional PNG CI chart output path")
    ap.add_argument("--title", default="Solitaire Winnability — Conservative 95% Wilson CIs (mt19937)")
    args = ap.parse_args()

    reports = [json.loads(p.read_text()) for p in args.inputs]

    print(f"# {args.title}\n")
    print(
        "| Game | RNG | Deals | Solved | Unsolvable | Unknown | Resolved % | Conservative 95% CI | CI Width | s/deal |"
    )
    print("|---|---|---:|---:|---:|---:|---:|---|---:|---:|")

    for r in reports:
        n = r["deals"]
        s, u, unk = r["solved"], r["unsolvable"], r["unknown"]
        lo, hi = conservative_winnability_ci(s, unk, n)
        resolved_pct = (s + u) * 100.0 / n if n else 0.0
        sp = r["seconds"] / n if n else 0.0
        print(
            f"| `{r['game']}` | `{r['rng']}` | {n:,} | {s:,} | {u:,} | {unk:,} | "
            f"{resolved_pct:.2f}% | `[{lo * 100:.2f}%, {hi * 100:.2f}%]` | "
            f"{(hi - lo) * 100:.2f} pp | {sp:.4f} |"
        )

    compared = [r for r in reports if r.get("comparison")]
    if compared:
        print("\n## Seed-for-Seed External Solver Audit\n")
        print(
            "| Game | Compared | Both Solved | Both Unsolv. | DB Resolved / Ext Unk | Ext Resolved / DB Unk | Contradictions |"
        )
        print("|---|---:|---:|---:|---:|---:|---:|")
        for r in compared:
            c = r["comparison"]
            db_res = c["db_solved_ext_unknown"] + c["db_unsolvable_ext_unknown"]
            ext_res = c["db_unknown_ext_solved"] + c["db_unknown_ext_unsolvable"]
            print(
                f"| `{r['game']}` | {c['compared']:,} | {c['both_solved']:,} | {c['both_unsolvable']:,} | "
                f"{db_res:,} | {ext_res:,} | **{len(c['contradictions'])}** |"
            )

    if args.chart is not None:
        import matplotlib.pyplot as plt

        labels = [f"{r['game']} (N={r['deals']:,})" for r in reports]
        y = list(range(len(reports)))
        fig, ax = plt.subplots(figsize=(10, max(4.2, 0.55 * len(reports) + 1.5)))

        for i, r in enumerate(reports):
            n = r["deals"]
            lo, hi = conservative_winnability_ci(r["solved"], r["unknown"], n)
            pt = r["solved"] / n * 100.0 if n else 0.0
            lo_p, hi_p = lo * 100.0, hi * 100.0
            ax.plot([lo_p, hi_p], [i, i], linewidth=5, solid_capstyle="round", color="#2563eb")
            ax.plot(pt, i, "o", color="#0f172a", markersize=5)
            ax.text(
                min(hi_p + 1.2, 101.0),
                i,
                f"[{lo_p:.1f}%, {hi_p:.1f}%]",
                va="center",
                fontsize=9,
            )

        ax.set_yticks(y)
        ax.set_yticklabels(labels)
        ax.invert_yaxis()
        ax.set_xlim(0, 118)
        ax.set_xlabel("Thoughtful Winnability (%) — Conservative 95% Wilson CI")
        ax.set_title(args.title)
        ax.grid(axis="x", alpha=0.3)
        fig.tight_layout()
        fig.savefig(args.chart, dpi=150)
        print(f"\nSaved chart to {args.chart}")


if __name__ == "__main__":
    main()
