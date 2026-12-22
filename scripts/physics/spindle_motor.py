"""Torque and power at the Intui lathe's spindle: StepperOnline A6 1.5 kW servo, belt 1.5:1.

Run: python3 scripts/physics/spindle_motor.py <out.png>  (needs matplotlib, numpy)
Motor figures from the maker's datasheet (A6M100-1500H2A1-M17). 10 % less for the oil seal (A6-RS
servo drive manual 10.6). Constant power above the motor's rated speed is on the safe side of the
maker's curves for the smaller motors (10.8). Assumed: 5 % belt loss.
"""
import math, sys
import numpy as np
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

P_KW, M_NM, RATIO, ETA, TOP = 0.9 * 1.5, 0.9 * 4.78, 1.5, 0.95, 3500.0
BLUE, ORANGE, INK, MUTED, GRID = "#257de0", "#f47230", "#0b0b0b", "#52514e", "#e4e3df"
BASE = P_KW * 60000 / (2 * math.pi * M_NM * RATIO)

def power(n):
    return np.minimum(2 * math.pi * n * M_NM * RATIO / 60000, P_KW) * ETA

def kc(h):  # C45, Kienzle kc1.1 1500, mc 0.22 (intuicam-tooling::material)
    return 1500 * h ** -0.22

# cuts in C45 with their speed (rpm) and torque (Nm): closed forms (Kienzle; Sandvik drilling torque)
f, vc = 0.2, 150.0
fc = kc(f * math.sin(math.radians(95))) * 0.75 * f
drill = kc(0.15 / 2 * math.sin(math.radians(59))) * 0.15 * 10**2 / 8000
CUTS = [("Turning Ø40, ap 0.75, f 0.2", 1000 * vc / (math.pi * 40), fc * 0.020),
        ("Turning Ø80, ap 0.75, f 0.2", 1000 * vc / (math.pi * 80), fc * 0.040),
        ("Drill Ø10, f 0.15 (HSS)", 1000 * 25 / (math.pi * 10), drill)]

plt.rcParams.update({"font.size": 10, "font.family": "DejaVu Sans", "axes.edgecolor": MUTED, "text.color": INK,
                     "axes.labelcolor": MUTED, "xtick.color": MUTED, "ytick.color": MUTED,
                     "axes.spines.top": False, "axes.spines.right": False})
n = np.linspace(1, TOP, 700)
fig, ax = plt.subplots(1, 2, figsize=(11, 4.4), facecolor="#ffffff")
for a, y, name in ((ax[0], power(n) * 60000 / (2 * math.pi * n), "Torque at the spindle, Nm"), (ax[1], power(n), "Power at the spindle, kW")):
    a.set_facecolor("#ffffff"); a.grid(color=GRID, lw=0.8); a.set_axisbelow(True)
    a.plot(n, y, color=BLUE, lw=2, label="Continuous limit")
    a.set_xlim(0, 3600); a.set_xlabel("Spindle speed, rpm"); a.set_title(name, loc="left", fontsize=11, color=INK)
for i, (label, rpm, m) in enumerate(CUTS):
    for a, y, off in ((ax[0], m, [(9, 6), (9, 4), (9, -15)][i]), (ax[1], 2 * math.pi * rpm * m / 60000, [(9, -13), (-60, 11), (9, -15)][i])):
        a.plot(rpm, y, "o", ms=9, color=ORANGE, mec="#ffffff", mew=2, label="Cut in C45 (calculated)" if i == 0 else None)
        a.annotate(label, (rpm, y), xytext=off, textcoords="offset points", fontsize=9)
ax[0].set_ylim(0, 17); ax[1].set_ylim(0, 1.8)
ax[0].annotate(f"{M_NM*RATIO*ETA:.2f} Nm to {BASE:.0f} rpm", (1990, 6.13), xytext=(60, 6.5), fontsize=9)
ax[1].annotate(f"{P_KW*ETA:.2f} kW", (2900, P_KW * ETA), xytext=(2900, 1.35), fontsize=9)
ax[0].legend(frameon=False, loc="upper right")
fig.text(0.01, 0.01, "Motor A6M100-1500H2A1-M17, 1500 W, 4.78 Nm at 3000 rpm, 10 % off for the oil seal (maker). Belt 1.5:1, 5 % loss assumed.", fontsize=8, color=MUTED)
fig.tight_layout(rect=(0, 0.04, 1, 1))
fig.savefig(sys.argv[1], dpi=130)
for c in CUTS: print(c)
