"""Figures for docs/plans/cutting-physics.md (mock-ups, computed with closed forms).

Run: python3 scripts/physics/plan_figures.py  (needs matplotlib, numpy)
Every number comes from a closed form named beside it; machine values are examples
(unverified) until measured on the owner's lathe.
"""
import math, os
import numpy as np
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

OUT = os.path.join(os.path.dirname(__file__), "..", "..", "docs", "images", "physics")
INK, MUTED, ACC, WARN, OK = "#1f2933", "#7b8794", "#2f6fdb", "#d64545", "#2f9e66"
plt.rcParams.update({"font.size": 9, "axes.edgecolor": MUTED, "axes.labelcolor": INK,
                     "xtick.color": MUTED, "ytick.color": MUTED, "axes.spines.top": False,
                     "axes.spines.right": False})

# C45 (VDI 3323 group 2): kc1.1 = 1500 N/mm², mc = 0.22 (intuicam-tooling::material)
KC11, MC, E = 1500.0, 0.22, 210_000.0
kc = lambda h: KC11 * h ** (-MC)            # Kienzle

fig, ax = plt.subplots(2, 2, figsize=(11, 7.2))
fig.suptitle("Cutting physics: what the user would see (mock-up, closed forms, example lathe)",
             color=INK, fontsize=11)

# (a) spindle power along a roughing job, P = Fc·vc
a = ax[0, 0]
t = np.linspace(0, 60, 1200)
ap = np.where(t < 18, 1.0, np.where(t < 30, 1.8, np.where(t < 45, 0.8, 0.4)))
f = np.where(t < 45, 0.20, 0.10)
vc = 80.0
P = kc(f) * ap * f * vc / 60e3                 # kW, Sandvik formula sheet
a.fill_between(t, P, color=ACC, alpha=0.25, lw=0)
a.plot(t, P, color=ACC, lw=1.4)
a.axhline(0.75, color=WARN, ls="--", lw=1)
a.text(1, 0.77, "spindle limit at this speed (example 0.75 kW)", color=WARN, fontsize=8)
a.annotate("ap 1.8 mm overloads the spindle:\nsplit into two passes", xy=(24, 1.0), xytext=(31, 1.08),
           color=WARN, fontsize=8, arrowprops=dict(arrowstyle="->", color=WARN))
for x, lab in [(9, "rough Ø40"), (24, "rough step"), (37, "rough"), (52, "finish")]:
    a.text(x, 0.03, lab, ha="center", color=MUTED, fontsize=7.5)
a.set(title="(a) Spindle power along the program", xlabel="program time (s)", ylabel="P (kW)",
      ylim=(0, 1.25))

# (b) diameter error from workpiece deflection under the passive force
b = ax[0, 1]
D, L = 16.0, 80.0
I = math.pi * D ** 4 / 64
fin_ap, fin_f = 0.5, 0.1
Fc = kc(fin_f) * fin_ap * fin_f
Fp = 0.6 * Fc                                   # Fp/Fc ratio: example (unverified)
z = np.linspace(0.5, L, 300)                    # distance from the chuck
d_cant = Fp * z ** 3 / (3 * E * I)              # Euler–Bernoulli cantilever
bb = L - z
d_prop = Fp * z ** 3 * bb ** 2 * (3 * L + bb) / (12 * E * I * L ** 3)  # propped cantilever
it7 = 0.018                                     # ISO 286-1 IT7, 10–18 mm
b.axhspan(0, it7 * 1e3, color=OK, alpha=0.12, lw=0)
b.text(2, it7 * 1e3 + 1, "IT7 zone width (ISO 286-1)", color=OK, fontsize=8)
b.plot(z, 2e3 * d_cant, color=WARN, lw=1.6, label="chuck only")
b.plot(z, 2e3 * d_prop, color=ACC, lw=1.6, label="chuck + tailstock")
b.set(title=f"(b) Diameter error of the finishing cut, Ø{D:.0f} × {L:.0f} mm, Fp ≈ {Fp:.0f} N",
      xlabel="distance from chuck (mm)", ylabel="2·δ (µm)")
b.legend(frameon=False, fontsize=8, loc="upper left", bbox_to_anchor=(0.02, 0.85))

# (c) stability lobes, SDOF toolpost mode (Tlusty / Altintas closed form), operating point
c = ax[1, 0]
rho = 7.85e-9                                   # t/mm³
A = math.pi * D ** 2 / 4
fn_wp = 1.875 ** 2 / (2 * math.pi * L ** 2) * math.sqrt(E * I / (rho * A))   # Hz, workpiece
fn, k, zeta = 180.0, 2000.0, 0.03               # toolpost mode: example values (unverified)
Ks = 0.5 * kc(0.1) * 0.1                        # N/mm per mm of depth (oriented, example)
w = np.linspace(fn * 1.0005, fn * 1.8, 6000)
r = w / fn
G = (1 - r ** 2 - 2j * zeta * r) / (k * ((1 - r ** 2) ** 2 + (2 * zeta * r) ** 2))  # mm/N
alim = -1.0 / (2 * Ks * G.real)                 # mm
eps = 2 * math.pi - 2 * np.arctan2(-G.imag, G.real)
grid = np.linspace(400, 3000, 2600)
env = np.full_like(grid, np.inf)
for lobe in range(0, 40):
    n = 60 * w / (lobe + eps / (2 * math.pi))
    c.plot(n, alim, color=ACC, lw=1.2)
    idx = np.clip(np.searchsorted(grid, n), 0, len(grid) - 1)
    inside = (n >= grid[0]) & (n <= grid[-1])
    np.minimum.at(env, idx[inside], alim[inside])   # lower envelope = stability limit
amin = alim.min()
c.fill_between(grid, 0, np.minimum(env, 4), color=OK, alpha=0.12, lw=0)
ap_op = 1.4
bad = grid[env < ap_op]
n_op = int(bad[np.argmin(abs(bad - 1500))])
win = (grid > n_op) & (grid < n_op + 700)
n_ok = int(grid[win][np.argmax(np.minimum(env[win], 50))] // 10 * 10)   # middle of the next pocket
c.plot([n_op], [ap_op], "o", color=WARN)
c.annotate(f"your cut: {n_op} rpm, ap {ap_op} mm chatters;\nat {n_ok} rpm (green ring) it is stable", xy=(n_op, ap_op),
           xytext=(1750, 3.3), color=WARN, fontsize=8,
           bbox=dict(boxstyle="round,pad=0.3", fc="white", ec=WARN, lw=0.6),
           arrowprops=dict(arrowstyle="->", color=WARN))
c.plot([n_ok], [ap_op], "o", mfc="white", color=OK)
c.set(xlim=(400, 3000), ylim=(0, 4), title=f"(c) Chatter map of this cut (toolpost mode {fn:.0f} Hz, example)",
      xlabel="spindle speed (rpm)", ylabel="depth of cut ap (mm)")
c.text(420, amin * 0.45, f"stable at any speed below {amin:.2f} mm", color=OK, fontsize=8)

# (d) surface profile left by the nose radius, with minimum chip thickness
d = ax[1, 1]
re, fz, hmin = 0.4, 0.12, 0.005
x = np.linspace(-1.5 * fz, 1.5 * fz, 1200)
xm = (x + fz / 2) % fz - fz / 2
prof = re - np.sqrt(re ** 2 - xm ** 2)
Rt = fz ** 2 / (8 * re)
Rt_b = Rt + hmin / 2 * (1 + re * hmin / fz ** 2)   # Brammertz (1961)
d.plot(x * 1e3, prof * 1e3, color=ACC, lw=1.5, label=f"kinematic Rt = f²/(8·rε) = {Rt*1e3:.1f} µm")
d.plot(x * 1e3, prof * Rt_b / Rt * 1e3, color=WARN, lw=1, ls="--",
       label=f"with minimum chip (Brammertz) ≈ {Rt_b*1e3:.1f} µm")
d.set(title=f"(d) Surface left by rε {re} mm at f {fz} mm/rev (Ra ≈ {fz**2/(32*re)*1e3:.1f} µm)",
      xlabel="along the axis (µm)", ylabel="height (µm)")
d.invert_yaxis()
d.legend(frameon=False, fontsize=8, loc="lower right")

fig.tight_layout()
fig.savefig(os.path.join(OUT, "mockup.png"), dpi=130)

# tiers vs latency budget
fig, a = plt.subplots(figsize=(11, 3.4))
rows = [("Edit → plan + post + readback (today, samples)", 0.057, 0.088, MUTED),
        ("Tier 0: chip section, forces, power, deflection, finish, lobe check", 0.088, 0.096, ACC),
        ("Tier 1: full chatter maps, feed schedule proposal (after the frame)", 0.1, 0.35, "#8e6bd6"),
        ("Tier 2: time-domain chatter + finish, fitting to measurements (on demand)", 0.5, 8, "#c98a1f")]
for i, (lab, s, e, col) in enumerate(rows):
    a.barh(i, e - s, left=s, color=col, height=0.55)
    a.text(s * 1.05 if i else s * 1.02, i - 0.42, lab, fontsize=8.5, color=INK, va="bottom")
a.axvline(0.1, color=WARN, ls="--", lw=1)
a.text(0.102, 3.55, "0.1 s: feels instant (NN/g)", color=WARN, fontsize=8)
a.axvline(1.0, color=WARN, ls=":", lw=1)
a.text(1.03, 3.55, "1 s: flow kept", color=WARN, fontsize=8)
a.set_xscale("log"); a.set_xlim(0.04, 12); a.set_ylim(3.9, -0.7); a.set_yticks([])
a.set_xlabel("seconds after a setting changes (log)")
a.set_title("Where each physics model runs, against the response-time budget (targets)", color=INK)
fig.tight_layout()
fig.savefig(os.path.join(OUT, "tiers.png"), dpi=130)
print("fn_wp", round(fn_wp), "Hz; Fc", round(Fc), "N; Fp", round(Fp), "N; 2δ tip", round(2e3 * d_cant[-1], 1), "µm")
