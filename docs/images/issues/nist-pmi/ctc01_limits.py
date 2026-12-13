"""NIST MBE PMI test case 1: the faces its toleranced sizes are linked to, top view.

cargo run -p intuicam-io --example pmi_callouts_json -- --faces nist_ctc_01_asme1_ap242-e1.stp > ctc01.json
python3 ctc01_limits.py ctc01.json out.png
"""
import json, sys
import numpy as np
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

d = json.load(open(sys.argv[1]))


def text(c):
    lo, hi = c["limits"]
    dev = lambda v: "0" if abs(v) < 5e-7 else f"{v:+g}"
    tol = f"±{hi:g}" if abs(lo + hi) < 5e-7 else f"{dev(hi)}/{dev(lo)}"
    return f"Ø{c['nominal']:g} {tol}"


colours = ["#d1495b", "#1f6fb4", "#2e933c", "#e8a33d", "#7b4fa0", "#00897b", "#6d4c41"]
fig, ax = plt.subplots(figsize=(12, 7), dpi=130)
for face in d["faces"]:
    v = np.array(face["vertices"])
    if len(v):
        ax.scatter(v[:, 0], v[:, 1], s=0.5, color="#c0c4c8")
for k, c in enumerate(d["callouts"]):
    pts = []
    for i in c["face_indices"]:
        face = next(x for x in d["faces"] if x["face_index"] == i)
        s = face["surface"].get("Cylinder")
        if s:
            o, r, a = np.array(s["origin"]), s["radius"], np.array(s["axis"], float)
            u = np.cross(a, [1, 0, 0] if abs(a[0]) < 0.9 else [0, 1, 0])
            u /= np.linalg.norm(u)
            v = np.cross(a, u)
            t = np.linspace(0, 2 * np.pi, 120)[:, None]
            ring = o + r * (np.cos(t) * u + np.sin(t) * v)
            ax.plot(ring[:, 0], ring[:, 1], color=colours[k], lw=2.2)
            pts.append(o)
    if pts:
        o = np.mean(pts, axis=0)
        ax.annotate(f"{text(c)}  ({len(c['face_indices'])} faces)", o[:2],
                    xytext=(o[0] + 18, o[1] + 22 - 9 * (k % 3)), fontsize=9, color=colours[k],
                    arrowprops=dict(arrowstyle="-", color=colours[k], lw=0.8))
ax.set_aspect("equal")
ax.set_xlabel("x (mm)")
ax.set_ylabel("y (mm)")
ax.set_title("NIST CTC 1 (drawing rev D): the seven toleranced diameters read from the AP242 file,\n"
             "drawn as the cylinders their PMI is linked to, seen from above (grey: vertices of all faces)", fontsize=10)
fig.tight_layout()
fig.savefig(sys.argv[2])
