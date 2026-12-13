"""NIST MBE PMI test case 10: the faces the 'Ø3.5 G6' callouts are linked to.

cargo run -p intuicam-io --example pmi_callouts_json -- --faces nist_ftc_10_asme1_ap242-e2.stp > ftc.json
(and the same for nist_stc_10_asme1_ap242-e2.stp > stc.json), then
python3 plot.py ftc.json stc.json out.png
"""
import json, sys
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

files = sys.argv[1:3]
out = sys.argv[3]
import numpy as np


def frame(d):
    """Two directions across the holes' axis, so the view looks down the holes."""
    i = d["callouts"][0]["face_indices"][0]
    face = next(x for x in d["faces"] if x["face_index"] == i)
    a = np.array(face["surface"]["Cylinder"]["axis"], float)
    u = np.cross(a, [1, 0, 0] if abs(a[0]) < 0.9 else [0, 1, 0])
    u /= np.linalg.norm(u)
    return u, np.cross(a, u)


fig, axs = plt.subplots(1, 2, figsize=(12, 7.5), dpi=130)
titles = ["FTC 10, AP242 e2: LIMITS_AND_FITS('G6','hole','','')",
          "STC 10, AP242 e2: LIMITS_AND_FITS('G','','6','')"]
colours = ["#d1495b", "#1f6fb4", "#2e933c"]
for ax, f, t in zip(axs, files, titles):
    d = json.load(open(f))
    u, w = frame(d)
    pr = lambda v: (np.array(v) @ u, np.array(v) @ w)
    for face in d["faces"]:
        x, y = pr(face["vertices"])
        ax.scatter(x, y, s=0.6, color="#9aa0a6")
    for k, c in enumerate(d["callouts"]):
        for i in c["face_indices"]:
            face = next(x for x in d["faces"] if x["face_index"] == i)
            x, y = pr(face["vertices"])
            ax.scatter(x, y, s=14, color=colours[k],
                       label=f"Ø{c['nominal']:g} {c['letter']}{c['grade']} -> face {i}")
    ax.set_aspect("equal")
    ax.set_title(t + f"\n{len(d['callouts'])} callouts read", fontsize=9)
    ax.set_xlabel("across the holes (mm)"); ax.set_ylabel("across the holes (mm)")
    ax.legend(fontsize=7, loc="upper center", bbox_to_anchor=(0.5, -0.1), ncol=2)
fig.suptitle("NIST MBE PMI test case 10, looking down the holes (drawing: three holes Ø3.5 G6)\nvertices of all faces in grey, the faces each callout is linked to in colour", fontsize=10)
fig.tight_layout(); fig.savefig(out)
