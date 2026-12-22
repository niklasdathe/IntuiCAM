"""Wall time of `intuicam plan --timings` (release build, 4-core cloud VM, 2026-12-22)."""
import sys
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

parts = [("Threaded sleeve", 0.12), ("Collar shaft", 0.29), ("Showcase sleeve", 0.85),
         ("Showcase shaft", 5.19)]
fig, ax = plt.subplots(figsize=(9, 2.8), dpi=200)
for i, (_, s) in enumerate(parts):
    ax.barh(i, s, color="#f4712f" if s > 2 else "#9aa4b2", height=0.55)
    ax.text(s + 0.06, i, f"{s:.2f} s", va="center", fontsize=10)
ax.set_yticks(range(len(parts)), [p[0] for p in parts]); ax.invert_yaxis(); ax.set_xlim(0, 6)
ax.set_title("Planning the showcase shaft takes seconds, mostly back turning", loc="left", fontsize=13)
ax.set_xlabel("Time of the plan stage (s), measured")
for s in ("top", "right", "left"): ax.spines[s].set_visible(False)
ax.tick_params(axis="y", length=0)
fig.savefig(sys.argv[1], bbox_inches="tight", facecolor="white")
