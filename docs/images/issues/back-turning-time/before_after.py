"""Plan stage of `intuicam plan --timings` before and after the roughing levels of back
turning test the holder against unmerged pieces (release build, 4-core cloud VM, middle of
three runs, 2026-12-22)."""
import sys
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

parts = [("Collar shaft", 0.28, 0.27), ("Showcase sleeve", 0.83, 0.69),
         ("Showcase shaft", 5.15, 2.62)]
fig, ax = plt.subplots(figsize=(9, 3.2), dpi=200)
for i, (_, before, after) in enumerate(parts):
    for dy, v, c, name in ((-0.18, before, "#9aa4b2", "Before"), (0.18, after, "#f4712f", "After")):
        ax.barh(i + dy, v, color=c, height=0.32, label=name if i == 0 else None)
        ax.text(v + 0.05, i + dy, f"{v:.2f} s", va="center", fontsize=9)
ax.set_yticks(range(len(parts)), [p[0] for p in parts]); ax.invert_yaxis(); ax.set_xlim(0, 6)
ax.set_title("Planning the showcase shaft takes half the time", loc="left", fontsize=13)
ax.set_xlabel("Time of the plan stage (s), measured")
for s in ("top", "right", "left"): ax.spines[s].set_visible(False)
ax.tick_params(axis="y", length=0); ax.legend(frameon=False, loc="upper right", fontsize=9)
fig.savefig(sys.argv[1], bbox_inches="tight", facecolor="white")
