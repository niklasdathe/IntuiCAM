"""Spindle power over the cutting time of a run, against what the spindle gives (issue #479).

usage: python3 load.py load.png

The CSV files next to this script hold the power `intuicam_nc::spindle_load` works out for
each 0.1 mm of feed (calculated for a sharp tool, not measured): the collar shaft on the
ModuLathe v2 as planned (`planned`) and with the first seven roughing passes deleted by hand
(`edited`), and the showcase sleeve's program before and after the planner fix (#520). Only the lines drawn are kept.
"""

import csv
import pathlib
import sys

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt

HERE = pathlib.Path(__file__).parent
RED, BLUE, INK, GREY = "#d1495b", "#2f6fb0", "#1f2933", "#8a939c"
plt.rcParams.update({"font.family": ["Inter", "DejaVu Sans"], "font.size": 11})


def load(name, first=0, last=10**9):
    rows = [r for r in csv.DictReader(open(HERE / f"{name}.csv")) if first <= int(r["line"]) <= last]
    t0 = float(rows[0]["t_s"])
    return [[float(r[k]) - (t0 if k == "t_s" else 0) for r in rows] for k in ("t_s", "power_kw", "available_kw")]


def panel(ax, bad, good, bad_label, good_label, title, end, legend="upper right"):
    ax.plot(bad[0], bad[1], color=RED, lw=1.8, label=bad_label)
    ax.plot(good[0], good[1], color=BLUE, lw=1.8, label=good_label)
    limit = max(good[2])
    ax.axhline(limit, color=INK, lw=1.2, ls="--")
    ax.text(end, limit + 0.12, f"the spindle gives {limit:.2f} kW", ha="right", color=INK)
    ax.set(xlim=(0, end), ylim=(0, None), ylabel="Cutting power (kW)", xlabel="Cutting time (s)")
    ax.set_title(title, loc="left", fontsize=13)
    ax.spines[["top", "right"]].set_visible(False)
    ax.legend(frameon=False, loc=legend)


fig, (a, b) = plt.subplots(2, 1, figsize=(9.5, 7.6), layout="constrained")
panel(
    a, load("edited", 60), load("planned", 58),
    "edited by hand: seven roughing passes deleted", "as planned",
    "An edited program that overloads the spindle is now refused (collar shaft)", 18,
)
panel(
    b, load("before", 232, 234), load("after", 235, 243),
    "before: full feed into the drill's cone", "after: feed lowered as the cut gets deeper",
    "It also found a pass of our own that would stall: boring past the drilled hole (sleeve)", 7, "upper left",
)
fig.savefig(sys.argv[1], dpi=170)
