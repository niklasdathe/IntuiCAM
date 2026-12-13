# Ø12 JS11 conformance zone (ISO 286-1, ISO 14253-1 U = 2 µm) against the hole ranges an HSS
# (IT12) and a solid carbide (IT9) drill are expected to cut (Gühring "Drill hole qualities").
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
fig, ax = plt.subplots(figsize=(8, 2.6), dpi=110)
ax.axvspan(-55, 55, color="#d3f9d8", label="Ø12 JS11 (±55 µm)")
ax.axvspan(-53, 53, color="#8ce99a", label="conformance zone (U = 2 µm)")
for y, (lo, hi, name, c) in enumerate([(-27, 180, "HSS drill (IT12): indeterminate", "#e8590c"),
                                       (-27, 43, "solid carbide drill (IT9): conforms", "#1971c2")]):
    ax.plot([lo, hi], [y + 1, y + 1], lw=8, color=c, solid_capstyle="butt")
    ax.text(hi + 4, y + 1, name, va="center", fontsize=9)
ax.set_ylim(0.3, 3.2); ax.set_yticks([]); ax.set_xlim(-80, 290)
ax.set_xlabel("deviation from Ø12 (µm)"); ax.legend(loc="upper right", fontsize=8)
ax.set_title("Drilled-only Ø12 bore: the drill's material decides")
fig.tight_layout(); fig.savefig("docs/images/issues/drill-material/ranges.png", bbox_inches="tight")
