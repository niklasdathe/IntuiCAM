"""Feed of each drill of the 12 mm set in C45 on the Intui lathe, with the turning formula
the planner used for drills and with the drilling formula.

Run: python3 scripts/physics/drill_feed.py <out.png>  (needs matplotlib)
Closed forms: Pc = vc ap fn kc / 60000 (turning, ap = D) and Pc = fn vc D kc / 240000 (Sandvik
Coromant drilling formulas), kc = 1500 h^-0.22 (C45). Table data for HSS: vc 30 m/min,
fn 0.0123 D (#462).
"""
import math, sys
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

M, BASE, TOP, VC = 0.9 * 4.78 * 1.5 * 0.95, 1997.8, 3500.0, 30.0
S = math.sin(math.radians(59))

def feed(d, turning):
    n = min(1000 * VC / (math.pi * d), TOP)
    limit = 2 * math.pi * n * M / 60000 * min(1.0, BASE / n)
    v = math.pi * d * n / 1000
    f = min(max(0.0123 * d, 0.03), 0.4)
    def p(f):
        if turning:
            return v * d * f * 1500 * (f * S) ** -0.22 / 60000
        return v * d * f * 1500 * (f / 2 * S) ** -0.22 / 240000
    k = 0
    while p(f) > limit and k < 60:
        f, k = f * 0.9, k + 1
    return f

D = [5, 8.5, 10, 12, 13, 16, 18]
old, new = [feed(d, True) for d in D], [feed(d, False) for d in D]
plt.rcParams.update({"font.size": 10, "axes.spines.top": False, "axes.spines.right": False, "axes.edgecolor": "#666666",
                     "xtick.color": "#666666", "ytick.color": "#666666", "text.color": "#191919"})
fig, a = plt.subplots(figsize=(8.5, 4.2), facecolor="white")
for off, y, c, l in ((-0.19, old, "#257de0", "Before: drill treated as a turning cut"), (0.19, new, "#f47230", "Drilling formula")):
    b = a.bar([i + off for i in range(len(D))], y, 0.36, color=c, label=l)
    a.bar_label(b, fmt="%.3f", fontsize=8, padding=2)
a.set_xticks(range(len(D)), [f"Ø{d:g}" for d in D]); a.grid(axis="y", color="#e6e6e6", lw=0.8); a.set_axisbelow(True)
a.set_title("Drill feed in C45 the 1.5 kW spindle allows, mm/rev (HSS, vc 30 m/min, calculated)", loc="left", fontsize=11)
a.legend(frameon=False, loc="upper right"); a.set_ylim(0, 0.23)
fig.tight_layout(); fig.savefig(sys.argv[1], dpi=130)
print(old, new)
