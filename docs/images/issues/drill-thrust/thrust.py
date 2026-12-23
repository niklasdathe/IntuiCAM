"""Thrust of a sharp twist drill in C45 at 0.012·d mm/rev: IntuiCAM before and after #488,
against the measured coefficients of a second source. Calculated, not measured here."""
import math, sys
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

SIN = math.sin(math.radians(59))
feed = lambda d: 0.012 * d
kc = lambda f, k=1500: k * (f / 2 * SIN) ** -0.22
before = lambda d: 0.25 * kc(feed(d)) * d * feed(d) * SIN
lb = lambda n: 4.448222 * n
edges = lambda d: lb(24000 * 2 * (feed(d) / 25.4) ** 0.8 * (d / 25.4) ** 0.8 * 1.355)
chisel = lambda d: lb(24000 * (d / 25.4) ** 2 * 0.030)
dubbel = lambda d: 2 * d / (2 * SIN) * (feed(d) / 2 * SIN) ** 0.57 * 1170

ds = [3 + 0.25 * i for i in range(61)]
fig, ax = plt.subplots(figsize=(9, 4.6), dpi=200)
after = [edges(d) + chisel(d) for d in ds]
ax.plot(ds, after, color="#f4712f", lw=2.5)
ax.plot(ds, [before(d) for d in ds], color="#3b8beb", lw=2.5)
ax.plot(ds[::6], [dubbel(d) for d in ds[::6]], "o", color="#444", ms=5)
ax.text(18.2, after[-1], "after: Machinery's Handbook,\nchisel edge included", va="center", color="#c4501a")
ax.text(18.2, before(18), "before: main edges only", va="center", color="#2465b0")
ax.text(18.2, dubbel(18) * 0.82, "dots: Dubbel, measured\non Ck 60 (harder steel)", va="center", color="#444")
ax.set_xlim(3, 25); ax.set_ylim(0); ax.set_xticks(range(3, 19, 3))
ax.set_xlabel("Drill diameter (mm)"); ax.set_ylabel("Thrust (N)")
ax.set_title("A drill pushes about three times as hard on the jaws as the check assumed", loc="left", fontsize=12.5)
for s in ("top", "right"): ax.spines[s].set_visible(False)
ax.grid(axis="y", alpha=0.25)
fig.savefig(sys.argv[1], bbox_inches="tight", facecolor="white")
print(before(10), after[28], dubbel(10), before(18), after[-1], dubbel(18))
