"""Cutting force of each operation of the showcase shaft, setup 1 (C45, ModuLathe v2), and
which of them the clamping check counts. Kienzle, kc1.1 1500, mc 0.22 (VDI 3323 group 2);
3.5 mm blade, feeds and depths from `intuicam plan` on 2026-12-22."""
import sys
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

force = lambda b, f: 1500 * f**-0.22 * b * f
rows = [("Parting off", force(3.5, 0.041), False), ("Grooving", force(3.5, 0.031), False),
        ("Rough turning", force(0.57, 0.200), True), ("Finish turning", force(0.40, 0.080), True)]
fig, ax = plt.subplots(figsize=(9, 3), dpi=200)
for i, (n, f, seen) in enumerate(rows):
    ax.barh(i, f, color="#3b8beb" if seen else "#f4712f", height=0.55)
    ax.text(f + 6, i, f"{f:.0f} N, {'checked' if seen else 'not checked'}", va="center", fontsize=10)
ax.set_yticks(range(len(rows)), [r[0] for r in rows]); ax.invert_yaxis(); ax.set_xlim(0, 560)
ax.set_title("The clamping check skipped the largest cutting forces", loc="left", fontsize=13)
ax.set_xlabel("Cutting force (N)")
for s in ("top", "right", "left"): ax.spines[s].set_visible(False)
ax.tick_params(axis="y", length=0)
fig.savefig(sys.argv[1], bbox_inches="tight", facecolor="white")
