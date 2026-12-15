#!/usr/bin/env python3
"""Render Phase 3 charts from landscape_atlas.json and lattice_sweep.json."""

import argparse
import json
from pathlib import Path


FAMILY_COLORS = {
    "Klondike": "#2563eb",
    "FreeCell": "#16a34a",
    "Spider & Scorpion": "#9333ea",
    "Yukon": "#ea580c",
    "Forty Thieves": "#0891b2",
    "Open Builders & Fans": "#ca8a04",
    "Canfield": "#db2777",
    "Removal & Pairing": "#dc2626",
    "Redeal, Gaps & Builders": "#4b5563",
}


def plot_atlas(atlas: dict, out_dir: Path) -> None:
    import matplotlib.pyplot as plt

    games = sorted(
        atlas["win_loss_games"],
        key=lambda g: (0.5 * (g["winnability_ci95"]["lo"] + g["winnability_ci95"]["hi"]), g["fair_win_rate"]),
        reverse=True,
    )
    # 1. Full-Taxonomy Winnability Atlas (horizontal CI bars)
    fig, ax = plt.subplots(figsize=(11, max(9.5, 0.28 * len(games) + 1.5)))
    for i, g in enumerate(games):
        lo = g["winnability_ci95"]["lo"] * 100.0
        hi = g["winnability_ci95"]["hi"] * 100.0
        fair = g["fair_win_rate"] * 100.0
        color = FAMILY_COLORS.get(g["family"], "#334155")
        ax.plot([lo, hi], [i, i], linewidth=4.5, solid_capstyle="round", color=color, alpha=0.85)
        ax.plot(fair, i, "D", color="#0f172a", markersize=4, label="Fair-play L0" if i == 0 else None)

    ax.set_yticks(range(len(games)))
    ax.set_yticklabels([g["game"] for g in games], fontsize=8.5)
    ax.invert_yaxis()
    ax.set_xlim(-2, 105)
    ax.set_xlabel("Win Rate (%) — Colored bar: Thoughtful 95% Wilson CI | Diamond: Fair-play L0")
    ax.set_title(
        f"Full-Taxonomy Winnability Atlas ({len(games)} Presets, seeds {atlas['seed_start']}..={atlas['seed_end']})"
    )
    ax.grid(axis="x", alpha=0.25)
    # Legend for families
    handles = [
        plt.Line2D([0], [0], color=c, lw=4, label=f)
        for f, c in FAMILY_COLORS.items()
        if any(g["family"] == f for g in games)
    ]
    handles.append(plt.Line2D([0], [0], marker="D", color="#0f172a", linestyle="None", markersize=5, label="Fair-play L0"))
    ax.legend(handles=handles, loc="lower right", fontsize=8, framealpha=0.92)
    fig.tight_layout()
    fig.savefig(out_dir / "phase3_taxonomy_atlas.png", dpi=150)
    plt.close(fig)

    # 2. 2D Solvability x Playability Landscape
    fig, ax = plt.subplots(figsize=(10.5, 7.2))
    ax.plot([0, 100], [0, 100], "--", color="#94a3b8", linewidth=1, label="Zero gap (Fair == Thoughtful)")
    for fam, color in FAMILY_COLORS.items():
        sub = [g for g in games if g["family"] == fam]
        if not sub:
            continue
        xs = [0.5 * (g["winnability_ci95"]["lo"] + g["winnability_ci95"]["hi"]) * 100.0 for g in sub]
        ys = [g["fair_win_rate"] * 100.0 for g in sub]
        sizes = [max(35.0, min(260.0, g["median_short_steps"] * 1.4)) for g in sub]
        ax.scatter(xs, ys, s=sizes, color=color, alpha=0.8, edgecolors="#0f172a", linewidths=0.6, label=fam)

    # Annotate notable games
    highlight = {
        "freecell", "bakers-game", "eight-off", "klondike", "klondike-draw3", "klondike-vegas",
        "spider", "spider-1suit", "spider-2suit", "forty-thieves", "pyramid", "tripeaks",
        "golf", "black-hole", "yukon", "canfield", "beleaguered-castle", "streets-and-alleys",
        "cruel", "la-belle-lucie", "montana", "elevens", "aces-up", "bakers-dozen",
    }
    for g in games:
        if g["game"] in highlight:
            x = 0.5 * (g["winnability_ci95"]["lo"] + g["winnability_ci95"]["hi"]) * 100.0
            y = g["fair_win_rate"] * 100.0
            ax.annotate(g["game"], (x, y), xytext=(4, 3), textcoords="offset points", fontsize=7.5)

    ax.set_xlim(-3, 105)
    ax.set_ylim(-3, 105)
    ax.set_xlabel("Thoughtful Winnability — 95% Wilson CI Midpoint (%)")
    ax.set_ylabel("Fair-Play Forgivingness — L0 Non-Peeking Win Rate (%)")
    ax.set_title("2D Solvability × Playability Landscape (bubble size = median shortened steps)")
    ax.grid(alpha=0.25)
    ax.legend(loc="upper left", fontsize=8, framealpha=0.92)
    fig.tight_layout()
    fig.savefig(out_dir / "phase3_2d_landscape.png", dpi=150)
    plt.close(fig)


def plot_lattices(lat_data: dict, out_dir: Path) -> None:
    import matplotlib.pyplot as plt

    by_name = {l["name"]: l for l in lat_data["lattices"]}
    fc = by_name.get("freecell_bakers")
    kl = by_name.get("klondike")
    if fc is None and kl is None:
        return
    fig, axes = plt.subplots(1, 2, figsize=(13, 5.4))

    # Panel A: FreeCell / Baker's Game phase transition curves (cells 0..4)
    ax = axes[0]
    if fc is not None:
        for build, ls in [("alt", "-"), ("suit", "--")]:
            for empty, marker, col in [("any", "o", "#16a34a"), ("king", "s", "#2563eb"), ("none", "^", "#dc2626")]:
                pts = sorted(
                    [p for p in fc["points"] if p["params"]["build"] == build and p["params"]["empty"] == empty],
                    key=lambda p: p["params"]["cells"],
                )
                xs = [p["params"]["cells"] for p in pts]
                ys = [0.5 * (p["winnability_ci95"]["lo"] + p["winnability_ci95"]["hi"]) * 100.0 for p in pts]
                bname = "Alt (FreeCell)" if build == "alt" else "Suit (Baker's)"
                ax.plot(xs, ys, linestyle=ls, marker=marker, color=col, linewidth=2, label=f"{bname}, empty={empty}")
        ax.set_xticks([0, 1, 2, 3, 4])
        ax.set_ylim(-3, 105)
        ax.set_xlabel("Number of Free Cells")
        ax.set_ylabel("Thoughtful Winnability (%)")
        ax.set_title(f"FreeCell / Baker's Game Phase Transitions\n({fc['compute_saved_pct']:.1f}% compute saved by monotonicity)")
        ax.grid(alpha=0.25)
        ax.legend(fontsize=7.8, loc="lower right")
    else:
        ax.axis("off")

    # Panel B: Klondike phase transition curves (passes: 1pass, 3pass, unlim) for Draw 1 & Draw 3 (alt build)
    ax = axes[1]
    if kl is not None:
        pass_order = ["1pass", "3pass", "unlim"]
        for draw, ls in [(1, "-"), (3, "--")]:
            for empty, marker, col in [("any", "o", "#16a34a"), ("king", "s", "#2563eb"), ("none", "^", "#dc2626")]:
                pts = [
                    p for p in kl["points"]
                    if p["params"]["draw"] == draw and p["params"]["empty"] == empty and p["params"]["build"] == "alt"
                ]
                pts.sort(key=lambda p: pass_order.index(p["params"]["passes"]))
                xs = list(range(len(pass_order)))
                ys = [0.5 * (p["winnability_ci95"]["lo"] + p["winnability_ci95"]["hi"]) * 100.0 for p in pts]
                ax.plot(xs, ys, linestyle=ls, marker=marker, color=col, linewidth=2, label=f"Draw {draw}, empty={empty}")
        ax.set_xticks([0, 1, 2])
        ax.set_xticklabels(["1-Pass (0 redeals)", "3-Pass (2 redeals)", "Unlimited"])
        ax.set_ylim(-3, 105)
        ax.set_xlabel("Stock Pass Limit (Alt-Color Building)")
        ax.set_ylabel("Thoughtful Winnability (%)")
        ax.set_title(f"Klondike Rule-Lattice Phase Transitions\n({kl['compute_saved_pct']:.1f}% compute saved by monotonicity)")
        ax.grid(alpha=0.25)
        ax.legend(fontsize=7.8, loc="upper left")
    else:
        ax.axis("off")

    fig.tight_layout()
    fig.savefig(out_dir / "phase3_lattice_transitions.png", dpi=150)
    plt.close(fig)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--atlas", type=Path, required=True)
    ap.add_argument("--lattice", type=Path, required=True)
    ap.add_argument("--out-dir", type=Path, required=True)
    args = ap.parse_args()

    args.out_dir.mkdir(parents=True, exist_ok=True)
    atlas = json.loads(args.atlas.read_text())
    lat = json.loads(args.lattice.read_text())

    plot_atlas(atlas, args.out_dir)
    plot_lattices(lat, args.out_dir)
    print(f"Saved Phase 3 charts to {args.out_dir}")


if __name__ == "__main__":
    main()
