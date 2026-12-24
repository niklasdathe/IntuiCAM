"""Plan stage of `intuicam plan --timings` before and after overlapping shapes are merged in
small groups (release build without link-time optimisation, 4-core cloud VM, middle of five
runs, 2026-12-24).

usage: python3 before_after.py before_after.png"""
import sys
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

parts = [("Threaded sleeve", 0.094, 0.042), ("Collar shaft", 0.324, 0.173),
         ("Showcase sleeve", 0.670, 0.190), ("Showcase shaft", 2.540, 0.802)]
fig, ax = plt.subplots(figsize=(9, 3.6), dpi=200)
for i, (_, before, after) in enumerate(parts):
    for dy, v, c, name in ((-0.18, before, "#9aa4b2", "Before"), (0.18, after, "#f4712f", "After")):
        ax.barh(i + dy, v, color=c, height=0.32, label=name if i == 0 else None)
        ax.text(v + 0.02, i + dy, f"{v:.2f} s", va="center", fontsize=9)
ax.set_yticks(range(len(parts)), [p[0] for p in parts]); ax.invert_yaxis(); ax.set_xlim(0, 2.9)
ax.set_title("Planning takes a third to a half of the time", loc="left", fontsize=13)
ax.set_xlabel("Time of the plan stage (s), measured")
for s in ("top", "right", "left"): ax.spines[s].set_visible(False)
ax.tick_params(axis="y", length=0); ax.legend(frameon=False, loc="upper right", fontsize=9)
fig.savefig(sys.argv[1], bbox_inches="tight", facecolor="white")
