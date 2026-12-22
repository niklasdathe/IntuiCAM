"""Clamping force VDI 3106 asks for, before and after the clamping check counts the
finishing cuts at shoulders (#465). Values from `intuicam plan` on the sample parts."""
import sys
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

parts = [("Collar shaft", 18.2, 24.8), ("Showcase shaft", 20.8, 45.3),
         ("Showcase sleeve", 24.6, 24.6)]
CHUCK = 14.0
fig, ax = plt.subplots(figsize=(9, 3.4), dpi=200)
for i, (_, before, after) in enumerate(parts):
    for dy, v, c in ((-0.18, before, "#9aa4b2"), (0.18, after, "#f4712f")):
        ax.barh(i + dy, v, color=c, height=0.32,
                label={-0.18: "Before", 0.18: "With the shoulder cuts"}[dy] if i == 0 else None)
        ax.text(v + 0.5, i + dy, f"{v:.1f} kN", va="center", fontsize=9)
ax.axvline(CHUCK, color="#333", lw=1, ls="--")
ax.text(CHUCK + 0.3, -0.52, "chuck gives 14 kN (estimate)", fontsize=8, va="center")
ax.set_yticks(range(len(parts)), [p[0] for p in parts]); ax.set_ylim(2.5, -0.7)
ax.set_xlim(0, 52)
ax.set_title("Finishing into a shoulder sets the clamping force of shafts", loc="left", fontsize=13)
ax.set_xlabel("Clamping force asked for by VDI 3106 (kN), calculated, C45")
for s in ("top", "right", "left"): ax.spines[s].set_visible(False)
ax.tick_params(axis="y", length=0); ax.legend(frameon=False, loc="lower right", fontsize=9)
fig.savefig(sys.argv[1], bbox_inches="tight", facecolor="white")
