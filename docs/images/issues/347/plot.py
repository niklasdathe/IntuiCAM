# Render for #347: the part section IntuiCAM plans (workpiece.section of `intuicam plan --json`)
# for collar_shaft_bodies_fits_occt.step, on main and with the fix; the planes where the three
# bodies touch (z = -12, -30) are drawn dashed. usage: plot.py main.json fixed.json out.png
import json, sys
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

fig, axes = plt.subplots(1, 2, figsize=(12, 3.8), dpi=110, sharey=True)
for ax, path, title in zip(axes, sys.argv[1:3], ["main: touching bodies read as a bore",
                                                  "fixed: the part as one body"]):
    sec = json.load(open(path))["workpiece"]["section"]
    z = [p["z"] for p in sec] + [sec[0]["z"]]
    r = [p["r"] for p in sec] + [sec[0]["r"]]
    ax.fill(z, r, color="#a5d8ff", alpha=0.6)
    ax.plot(z, r, color="#1864ab", lw=1.4)
    for zc in (-12, -30):
        ax.axvline(zc, color="#868e96", ls="--", lw=1)
    ax.set_title(title); ax.set_xlabel("z (mm)"); ax.set_aspect("equal"); ax.grid(alpha=0.3)
axes[0].set_ylabel("r (mm)")
fig.suptitle("collar_shaft_bodies_fits_occt.step (3 touching solids, cut at z = -12 and -30)")
fig.tight_layout(); fig.savefig(sys.argv[3], bbox_inches="tight")
