"""Force of a finishing cut in C45 along the shaft and at a 6 mm shoulder, by Kienzle
(kc1.1 1500, mc 0.22): 0.4 mm of allowance, 0.12 mm/rev, edge parallel to the shoulder."""
import sys
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

force = lambda b, h: 1500 * b * h ** (1 - 0.22)
rows = [("Along the shaft\n(what the check uses)", force(0.4, 0.12), "#3b8beb"),
        ("Last turns into a\n6 mm shoulder", force(6.0, 0.12), "#f4712f")]
fig, ax = plt.subplots(figsize=(9, 2.4), dpi=200)
for i, (_, f, c) in enumerate(rows):
    ax.barh(i, f, color=c, height=0.55)
    ax.text(f + 20, i, f"{f:.0f} N", va="center", fontsize=10)
ax.set_yticks(range(2), [r[0] for r in rows]); ax.invert_yaxis(); ax.set_xlim(0, 2000)
ax.set_title("A finishing pass loads the chuck most at the shoulder", loc="left", fontsize=13)
ax.set_xlabel("Cutting force (N), calculated")
for s in ("top", "right", "left"): ax.spines[s].set_visible(False)
ax.tick_params(axis="y", length=0)
fig.savefig(sys.argv[1], bbox_inches="tight", facecolor="white")
