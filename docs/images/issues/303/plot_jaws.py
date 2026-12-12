import json, re, sys
import matplotlib; matplotlib.use("Agg")
import matplotlib.pyplot as plt
from matplotlib.patches import Polygon

def path(ngc):
    x = z = None; mode = 0; segs = []
    for line in open(ngc):
        s = re.sub(r'\(.*?\)', '', line).upper().strip()
        if not s or s.startswith('%'): continue
        for g in re.findall(r'G0*(\d+)', s):
            if g in ('0', '1', '2', '3'): mode = int(g)
        m = dict((k, float(v)) for k, v in re.findall(r'([XZ])(-?\d*\.?\d+)', s))
        if 'X' in m or 'Z' in m:
            nr = m['X'] / 2 if 'X' in m else x
            nz = m.get('Z', z)
            if x is not None and z is not None and nr is not None and nz is not None:
                segs.append((mode, (z, x), (nz, nr)))
            x, z = nr, nz
    return segs

def panel(ax, js, ngc, title):
    p = json.load(open(js))
    wp = p['op2']['plan']['workpiece']
    sec = [(q['z'], q['r']) for q in wp['section']]
    for i, c in enumerate(wp['chuck']):
        ax.add_patch(Polygon([(q['z'], q['r']) for q in c], closed=True, fc='#f4b183' if i else '#bfbfbf',
                             ec='#7f3f00' if i else '#404040', lw=0.8, alpha=0.85,
                             label='soft jaw' if i else 'chuck body'))
    ax.add_patch(Polygon(sec, closed=True, fc='#9dc3e6', ec='#1f4e79', lw=1.0, alpha=0.9, label='part'))
    for mode, a, b in path(ngc):
        if mode == 0:
            ax.plot([a[0], b[0]], [a[1], b[1]], color='r', ls='--', lw=0.5)
        else:
            ax.plot([a[0], b[0]], [a[1], b[1]], color='#00a000', lw=0.8)
    ax.plot([], [], 'r--', lw=0.5, label='rapid'); ax.plot([], [], color='#00a000', label='feed')
    dt = p['datum_transfer']
    ax.axvline(wp['chuck_face'], color='k', lw=0.6, ls=':')
    ax.set_xlim(-140, 20); ax.set_ylim(-2, 70); ax.set_aspect('equal')
    ax.set_xlabel('Z (mm, setup 2 / G55)'); ax.set_ylabel('radius (mm)')
    crit = [w['message'] for w in p['op2']['plan']['warnings'] if w['severity'].lower() == 'critical']
    ax.set_title(title + f"\njaw face z={wp['chuck_face']:.1f}, backstop z={dt['axial_datum']['z_back_mm']:.2f}", fontsize=9)
    ax.legend(loc='upper right', fontsize=7)
    ax.text(-138, 68, "\n".join(c[:95] + ('…' if len(c) > 95 else '') for c in crit) or 'no critical finding', fontsize=6.5, va='top', color='#a00000' if crit else '#006000')
    ax.grid(alpha=.3)

args = sys.argv[1:]
out = args.pop()
n = len(args) // 3
fig, axs = plt.subplots(n, 1, figsize=(10, 4.4 * n), squeeze=False); axs = axs[:, 0]
for i in range(n):
    panel(axs[i], args[3 * i], args[3 * i + 1], args[3 * i + 2])
fig.tight_layout(); fig.savefig(out, dpi=130)
