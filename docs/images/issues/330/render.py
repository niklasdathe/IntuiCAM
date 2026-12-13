#!/usr/bin/env python3
"""render.py before.json after.json part.oloop OP zlim rlim title out.png

Issue #330: the grooving operation OP of two plans (`intuicam plan --json`) side by side,
over the part (grey) and the material the operations before it leave standing (orange,
their feed sweeps taken from the bar). `part.oloop` is the generator's loop in the plans' setup frame (`orient.py` of the
adversarial tools). Rapids dashed red, feeds solid blue; the blade
outline is drawn black at the end of every rapid that ends in material, green at the
bottom of every plunge.
"""
import json, sys
import matplotlib; matplotlib.use('Agg'); import matplotlib.pyplot as plt
from shapely.geometry import Polygon, MultiPoint, box
from shapely.ops import unary_union

bj, aj, loopf, op, zl, rl, title, out = sys.argv[1:9]
op = int(op); zl = list(map(float, zl.split(','))); rl = list(map(float, rl.split(',')))

def loop(js):
    o = open(loopf).read()
    return Polygon([tuple(map(float, p.split(','))) for p in o.split()]).buffer(0)

def standing(j):
    w = j['workpiece']
    m = box(w['chuck_face'], 0, w['stock_front'], w['stock_radius'])
    sw = []
    for o in j['operations'][:op]:
        k = [(v['z'], v['r']) for v in o['outline']]
        p = o['path']; a = (p['start']['z'], p['start']['r'])
        for mv in p['moves']:
            b = (mv['to']['z'], mv['to']['r'])
            if mv['kind'] != 'Rapid':
                sw.append(MultiPoint([(a[0]+x, a[1]+y) for x, y in k] + [(b[0]+x, b[1]+y) for x, y in k]).convex_hull)
            a = b
    return m.difference(unary_union(sw))

def fill(ax, g, **kw):
    for p in getattr(g, 'geoms', [g]):
        if p.geom_type == 'Polygon' and not p.is_empty:
            x, y = p.exterior.xy; ax.fill(x, y, **kw)

fig, axs = plt.subplots(1, 2, figsize=(12, 5), dpi=110)
for ax, js, name in zip(axs, (bj, aj), ('before (main)', 'after (this PR)')):
    j = json.load(open(js)); part = loop(js); st = standing(j).difference(part)
    win = box(zl[0], rl[0], zl[1], rl[1])
    fill(ax, st.intersection(win), color='#f0a040', alpha=.8)
    fill(ax, part.intersection(win), color='#888', alpha=.8)
    o = j['operations'][op]; k = [(v['z'], v['r']) for v in o['outline']]
    p = o['path']; a = (p['start']['z'], p['start']['r'])
    mvs = p['moves']
    for i, mv in enumerate(mvs):
        b = (mv['to']['z'], mv['to']['r']); rapid = mv['kind'] == 'Rapid'
        nxt = mvs[i + 1]['to']['r'] if i + 1 < len(mvs) else b[1]
        if b[1] < a[1] - 1e-9 and nxt > b[1] + 1e-9:
            x, y = Polygon([(b[0]+x, b[1]+y) for x, y in k]).exterior.xy
            ax.plot(x, y, '-', color='C2', lw=0.8)
        ax.plot([a[0], b[0]], [a[1], b[1]], '--' if rapid else '-',
                color='C3' if rapid else 'C0', lw=1.2 if rapid else 0.9)
        if rapid and b[1] < a[1]:
            blade = Polygon([(b[0]+x, b[1]+y) for x, y in k])
            if blade.intersects(st.buffer(-1e-3)) or blade.intersects(part.buffer(-1e-3)):
                x, y = blade.exterior.xy; ax.plot(x, y, 'k-', lw=0.8)
        a = b
    ax.set_xlim(*zl); ax.set_ylim(*rl); ax.set_aspect('equal'); ax.grid(alpha=.3)
    ax.set_title(f'{name}: {o["kind"]} {o["tool_id"]}', fontsize=9)
    ax.set_xlabel('z (mm)'); ax.set_ylabel('r (mm)')
axs[0].plot([], [], 'C3--', label='rapid'); axs[0].plot([], [], 'C0-', label='feed')
axs[0].fill([], [], color='#f0a040', label='standing material'); axs[0].fill([], [], color='#888', label='part')
axs[0].legend(fontsize=7, loc='upper left')
fig.suptitle(title, fontsize=10); fig.tight_layout(); fig.savefig(out)
