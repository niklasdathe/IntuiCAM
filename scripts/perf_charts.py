#!/usr/bin/env python3
"""Charts of an `intuicam-perf run` JSON file (docs/perf/methodology.md).

    python3 scripts/perf_charts.py docs/perf/data/<run>.json docs/perf/img

Writes stages.png/.svg (where a pass's time goes, per case) and scaling.png/.svg
(log-log time against size per scale set, medians with their 95 % intervals).
Needs matplotlib. Statistics follow intuicam-perf's: median, order-statistic CI.
"""
import json
import math
import sys
from pathlib import Path

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt  # noqa: E402
from matplotlib.ticker import FuncFormatter  # noqa: E402

# reference categorical palette (light), fixed order; ink and chrome per the dataviz spec
SERIES = ["#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac", "#008a17", "#6a4ce2", "#ec4647"]
INK, INK2, GRID, AXIS = "#191919", "#666666", "#e7e7e7", "#c2c2c2"
OTHER = "#b4b4b4"

STAGES = [  # (label, span paths summed), in pipeline order
    ("STEP read", ["step.parse", "step.brep", "step.faces"]),
    ("tessellation", ["step.tessellate"]),
    ("analysis", ["analysis"]),
    ("plan (incl. its simulation)", ["plan"]),
    ("post", ["post"]),
    ("readback (incl. re-simulation)", ["readback"]),
]


def median(xs):
    s = sorted(xs)
    h = (len(s) - 1) * 0.5
    i = math.floor(h)
    return s[i] + (h - i) * (s[min(i + 1, len(s) - 1)] - s[i])


def binom_cdf(n, k):
    return sum(math.comb(n, i) for i in range(k + 1)) / 2**n


def ci(xs):
    s = sorted(xs)
    n = len(s)
    l = 1
    while l < n // 2 and binom_cdf(n, l) <= 0.025:
        l += 1
    if binom_cdf(n, l - 1) > 0.025:
        return s[0], s[-1]
    return s[l - 1], s[n - l]


def style(ax):
    for side in ("top", "right"):
        ax.spines[side].set_visible(False)
    for side in ("left", "bottom"):
        ax.spines[side].set_color(AXIS)
    ax.tick_params(colors=INK2, labelsize=9)
    ax.grid(True, color=GRID, linewidth=0.6)
    ax.set_axisbelow(True)


def stage_chart(run, out):
    cases = [c for c in run["cases"] if c["set"] in ("samples", "step", "step-grooves", "grooves", "mesh", "profile")]
    fig, ax = plt.subplots(figsize=(9, 0.36 * len(cases) + 1.6))
    names = [c["name"] for c in cases][::-1]
    seen = set()

    def once(label):
        if label in seen:
            return None
        seen.add(label)
        return label
    for row, c in enumerate(cases[::-1]):
        total = median(c["total"])
        left = 0.0
        for k, (label, paths) in enumerate(STAGES):
            m = sum(median(c["spans"][p]) for p in paths if p in c["spans"])
            share = m / total
            if share > 0:
                ax.barh(row, share, left=left, color=SERIES[k], height=0.62,
                        edgecolor="white", linewidth=1.5, label=once(label))
            left += share
        ax.barh(row, max(0.0, 1 - left), left=left, color=OTHER, height=0.62, edgecolor="white",
                linewidth=1.5, label=once("outside the spans"))
        ax.text(1.01, row, f"{total * 1e3:,.0f} ms", va="center", fontsize=8.5, color=INK)
    ax.set_yticks(range(len(names)), names, fontsize=9, color=INK)
    ax.set_xlim(0, 1)
    ax.xaxis.set_major_formatter(FuncFormatter(lambda v, _: f"{v:.0%}"))
    style(ax)
    ax.grid(False, axis="y")
    ax.set_title("Where one pass spends its time (share of the median pass; median pass time at right)",
                 fontsize=10.5, color=INK, loc="left")
    handles, labels = ax.get_legend_handles_labels()
    order = [l for l, _ in STAGES] + ["outside the spans"]
    pairs = sorted(zip(handles, labels), key=lambda hl: order.index(hl[1]))
    handles, labels = [h for h, _ in pairs], [l for _, l in pairs]
    ax.legend(handles, labels, ncol=4, fontsize=8.5, frameon=False, loc="upper left",
              bbox_to_anchor=(0, -0.04 - 0.9 / len(cases)), labelcolor=INK2)
    fig.tight_layout()
    for ext in ("png", "svg"):
        fig.savefig(out / f"stages.{ext}", dpi=160, bbox_inches="tight")
    plt.close(fig)


SCALE = {
    "grooves": ("Grooved shaft, mesh input", "grooves n"),
    "step-grooves": ("Grooved shaft, STEP input", "grooves n"),
    "mesh": ("Collar shaft, mesh resolution", "angular segments k"),
    "profile": ("Wave shaft, profile resolution", "profile segments m"),
}
LINES = [("pass", None), ("STEP read", ["step.parse", "step.brep", "step.faces"]), ("tessellation", ["step.tessellate"]),
         ("analysis", ["analysis"]), ("plan", ["plan"]), ("post", ["post"]), ("readback", ["readback"])]


def scaling_chart(run, out):
    sets = [s for s in SCALE if any(c["set"] == s for c in run["cases"])]
    fig, axes = plt.subplots(1, len(sets), figsize=(4.2 * len(sets), 3.9), squeeze=False)
    for ax, s in zip(axes[0], sets):
        cs = sorted((c for c in run["cases"] if c["set"] == s), key=lambda c: c["size"])
        xs = [c["size"] for c in cs]
        for k, (label, paths) in enumerate(LINES):
            if paths is None:
                series = [c["total"] for c in cs]
                color = INK
            else:
                if not all(p in c["spans"] for c in cs for p in paths):
                    continue
                series = [[sum(v) for v in zip(*(c["spans"][p] for p in paths))] for c in cs]
                color = SERIES[k - 1]
            ys = [median(v) * 1e3 for v in series]
            lo = [y - ci(v)[0] * 1e3 for y, v in zip(ys, series)]
            hi = [ci(v)[1] * 1e3 - y for y, v in zip(ys, series)]
            ax.errorbar(xs, ys, yerr=[lo, hi], color=color, linewidth=2 if paths is None else 1.6,
                        marker="o", markersize=4.5, capsize=2.5, label=label)
        ax.set_xscale("log")
        ax.set_yscale("log")
        style(ax)
        ax.set_title(SCALE[s][0], fontsize=10, color=INK, loc="left")
        ax.set_xlabel(SCALE[s][1], fontsize=9, color=INK2)
        ax.set_ylabel("median ms (95 % CI)", fontsize=9, color=INK2)
        ax.legend(fontsize=7.5, frameon=False, labelcolor=INK2)
    fig.tight_layout()
    for ext in ("png", "svg"):
        fig.savefig(out / f"scaling.{ext}", dpi=160, bbox_inches="tight")
    plt.close(fig)


def main():
    run = json.loads(Path(sys.argv[1]).read_text())
    out = Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    plt.rcParams["font.family"] = "DejaVu Sans"
    stage_chart(run, out)
    scaling_chart(run, out)


if __name__ == "__main__":
    main()
