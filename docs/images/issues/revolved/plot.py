# Render for the revolved-spline exact section: our chords against Open CASCADE's section.
# usage: plot.py <ours.json from exact_section_json> <occt *_section_occt.json> <title> <out.png>
import json, sys, math
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

ours, occt, title, out = sys.argv[1:5]
pieces = json.load(open(ours))["pieces"]
segs = []
for p in pieces:
    s = p["shape"]["Line"]
    segs.append(((s["a"]["z"], s["a"]["r"]), (s["b"]["z"], s["b"]["r"]), p["face_index"]))
oc = json.load(open(occt))

def dist(p, a, b):
    dz, dr = b[0] - a[0], b[1] - a[1]
    l2 = dz * dz + dr * dr
    t = 0 if l2 == 0 else max(0, min(1, ((p[0] - a[0]) * dz + (p[1] - a[1]) * dr) / l2))
    return math.hypot(p[0] - a[0] - t * dz, p[1] - a[1] - t * dr)

fig, (ax1, ax2) = plt.subplots(1, 2, figsize=(12, 4.2), dpi=110)
faces = sorted({f for *_, f in segs})
curved = [f for f in faces if sum(1 for *_, g in segs if g == f) > 3]
for a, b, f in segs:
    c = "#d9480f" if f in curved else "#495057"
    ax1.plot([a[0], b[0]], [a[1], b[1]], color=c, lw=1.6)
    if f in curved:
        ax1.plot([a[0]], [a[1]], ".", color=c, ms=3)
pts = []
for e in oc["edges"]:
    pts += e.get("points", [])
ax1.plot([p[0] for p in pts], [p[1] for p in pts], "+", color="#1971c2", ms=3, alpha=0.6,
         label="Open CASCADE section points")
ax1.plot([], [], color="#d9480f", label="IntuiCAM chords of the revolved B-spline face")
ax1.plot([], [], color="#495057", label="IntuiCAM analytic faces")
ax1.set_aspect("equal"); ax1.set_xlabel("z (mm)"); ax1.set_ylabel("r (mm)")
ax1.set_title(title); ax1.grid(alpha=0.3)
ax1.legend(fontsize=8, loc="upper center", bbox_to_anchor=(0.5, -0.45), ncol=1)
dev = [(p[0], 1000 * min(dist(p, a, b) for a, b, _ in segs)) for p in pts]
ax2.plot([d[0] for d in dev], [d[1] for d in dev], ".", color="#1971c2", ms=4)
ax2.axhline(0.5, color="#c92a2a", ls="--", label="bound MERIDIAN_CHORD = 0.5 µm")
ax2.set_xlabel("z (mm)"); ax2.set_ylabel("distance to our chords (µm)")
ax2.set_title("Open CASCADE points vs IntuiCAM section"); ax2.legend(fontsize=8); ax2.grid(alpha=0.3)
ax2.set_ylim(0, 0.6)
fig.tight_layout(); fig.savefig(out, bbox_inches="tight")
print(out, "max", max(d[1] for d in dev), "µm")
