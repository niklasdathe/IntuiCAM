"""Power of one rest roughing level of the showcase shaft on the Intui lathe.

usage: python3 pass.py pass.png

`pass.csv`: the power `intuicam_nc::spindle_load` works out per 0.1 mm of feed (calculated
for a sharp tool, not measured), setup 1 of the two-setup plan, program line 363.
"""

import csv
import pathlib
import sys

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt

plt.rcParams.update({"font.family": ["Inter", "DejaVu Sans"], "font.size": 11})
rows = list(csv.DictReader(open(pathlib.Path(__file__).parent / "pass.csv")))
t, times, power = 0.0, [], []
for r in rows:
    times.append(t)
    power.append(float(r["power_kw"]))
    t += float(r["seconds"])
ramp = [i for i, r in enumerate(rows) if r["line"] == "363"]
limit = float(rows[0]["available_kw"])
fig, ax = plt.subplots(figsize=(9.5, 4), layout="constrained")
ax.plot(times, power, color="#d1495b", lw=1.8)
ax.axhline(limit, color="#1f2933", lw=1.2, ls="--")
end = times[ramp[-1]] + 2.5
ax.text(end, limit + 0.06, f"the spindle gives {limit:.2f} kW", ha="right")
i = ramp[-1]
ax.annotate(
    "the tool dips in steeply at Z -21.7 to -21.8:\n"
    f"{power[i]:.2f} kW at the lowest feed, 0.03 mm/rev",
    (times[i], power[i]), (times[i] + 0.35, power[i] - 0.35),
    arrowprops={"arrowstyle": "-", "color": "#8a939c"},
)
ax.set(xlim=(times[ramp[0]] - 2.5, end), ylim=(0, None), xlabel="Cutting time (s)", ylabel="Cutting power (kW)")
ax.set_title("Showcase shaft, rest roughing: one steep dip slows the spindle down", loc="left", fontsize=13)
ax.spines[["top", "right"]].set_visible(False)
fig.savefig(sys.argv[1], dpi=170)
