"""Clamping force the showcase parts need (#443), from `intuicam plan` in C45 on the
ModuLathe v2 chuck: static force of VDI 3106:2004-04 eq. 16 and the force that just holds
the cut. Values read from `SetupPlan::clamping` on 2026-12-22."""
import sys
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

rows = [  # label, just holds (kN), VDI 3106 (kN)
    ("Shaft, setup 1\nhard jaws, 84 mm out", 2.82, 20.96),
    ("Shaft, setup 2\nsoft jaws, 64 mm out", 7.12, 63.62),
    ("Sleeve, setup 1\nhard jaws, 50 mm out", 3.79, 24.88),
    ("Sleeve, setup 2\nsoft jaws, 30 mm out", 3.56, 23.70),
]
chuck = 14.0
fig, ax = plt.subplots(figsize=(10, 4.4), dpi=200)
for i, (_, hold, vdi) in enumerate(rows):
    ax.plot([hold, vdi], [i, i], color="#d5d5d5", lw=3, zorder=1)
    ax.scatter([hold], [i], s=90, color="#3b8beb", zorder=3, label="Just holds the cut" if i == 0 else None)
    ax.scatter([vdi], [i], s=90, color="#f4712f", marker="D", zorder=3, label="VDI 3106 with safety factors" if i == 0 else None)
    ax.text(hold - 0.9, i, f"{hold:.1f}", ha="right", va="center", fontsize=10)
    ax.text(vdi + 1.1, i, f"{vdi:.1f}", ha="left", va="center", fontsize=10)
ax.axvline(chuck, color="#333", lw=1.3, ls="--", zorder=0)
ax.text(chuck + 0.6, -0.62, "chuck gives 14 kN", fontsize=10, va="center")
ax.set_yticks(range(len(rows)), [r[0] for r in rows])
ax.set_ylim(len(rows) - 0.5, -0.9)
ax.set_xlim(0, 72)
ax.set_xlabel("Clamping force (kN)")
ax.set_title("The chuck holds both sample parts, but below the guideline's margin", loc="left", fontsize=13, pad=30)
ax.legend(loc="lower left", bbox_to_anchor=(0, 1.0), ncols=2, frameon=False)
for s in ("top", "right", "left"):
    ax.spines[s].set_visible(False)
ax.tick_params(axis="y", length=0)
ax.grid(axis="x", color="#eee", zorder=0)
fig.savefig(sys.argv[1], bbox_inches="tight", facecolor="white")
