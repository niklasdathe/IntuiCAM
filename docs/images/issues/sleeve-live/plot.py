"""Stepped drilling of the M24 sleeve in live LinuxCNC (bench-linuxcnc).

Run the live test with INTUICAM_KEEP_SLEEVE_TRACE=/tmp/sleeve/trace.csv, then
python3 plot.py /tmp/sleeve/trace.csv out.png
"""
import csv, math, sys
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

trace, out = sys.argv[1], sys.argv[2]
g54z, g54x = map(float, open(trace + ".g54").read().split())
rows = list(csv.DictReader(open(trace)))
d1 = 24.0 - 1.25 * math.sqrt(3) / 2 * 1.5
sink = 12.0 - d1 / 2
sec = [(-30, 8), (-30, 18), (-1, 18), (0, 17), (0, 12), (-sink, d1 / 2), (-16, d1 / 2),
       (-16, 12.25), (-19, 12.25), (-19, 8), (-30, 8)]
fig, ax = plt.subplots(figsize=(9, 4.6), dpi=150)
for s in (1, -1):
    ax.fill([p[0] for p in sec], [s * p[1] for p in sec], color="#d9dde3", ec="#555", lw=1)
h = lambda d: d / 2 / math.tan(math.radians(59))
colours = {15: "#1f6fb4", 16: "#d1495b"}
for tool, dia, want in ((15, 18.0, -23.807), (16, 16.0, -35.807)):
    zs = [float(r["z_mm"]) - g54z for r in rows if int(float(r["tool"])) == tool]
    deep = min(zs)
    c = colours[tool]
    full = deep + h(dia)
    ax.plot([5, full, deep, full, 5], [dia / 2, dia / 2, 0, -dia / 2, -dia / 2], color=c, lw=1.4,
            label=f"T{tool} Ø{dia:g} drill at its deepest: tip {deep:.3f} (closed form {want})")
    ax.plot(zs, [0] * len(zs), color=c, lw=4, alpha=0.35)
ax.axhline(0, color="#888", lw=0.6, ls="-.")
ax.set_xlim(-40, 6); ax.set_ylim(-20, 20); ax.set_aspect("equal")
ax.set_xlabel("z (mm)"); ax.set_ylabel("r (mm)")
ax.set_title("M24 sleeve, Paulimot set + MK2 drills: deepest point of each drill in LinuxCNC's trace")
ax.legend(loc="lower left", fontsize=7.5)
fig.tight_layout(); fig.savefig(out)
