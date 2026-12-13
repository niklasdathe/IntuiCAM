#!/usr/bin/env python3
"""Before/after render for #299: `intuicam plan p120.stl --json before.json` on main and
after.json on the fix (p120.stl/.loop from gen.py 120, orient.py from the adversarial
scripts), then `render.py out.png` with the paths below edited. Draws the part, the bar,
both roughing operations and the SDJCR holder at the valley floor."""
import json,sys,subprocess
import matplotlib; matplotlib.use('Agg'); import matplotlib.pyplot as plt
from matplotlib.patches import Polygon as P
def loop(js,lf):
    ol=subprocess.run(['python3','orient.py',lf,js],capture_output=True,text=True).stdout
    return [tuple(map(float,p.split(','))) for p in ol.split()]
def panel(ax,js,lf,title,hold):
    j=json.load(open(js)); pts=loop(js,lf)
    sr=j['workpiece']['stock_radius']
    ax.fill([-95,5,5,-95],[0,0,sr,sr],color='#f4d58d',alpha=.5,label='bar')
    ax.add_patch(P(pts,closed=True,color='#777',alpha=.85,label='part'))
    for oi,c in ((1,'C1'),(2,'C2')):
        o=j['operations'][oi]; p=o['path']; a=(p['start']['z'],p['start']['r'])
        for m in p['moves']:
            b=(m['to']['z'],m['to']['r'])
            if m['kind']=='Rapid': ax.plot([a[0],b[0]],[a[1],b[1]],':',color=c,lw=0.5)
            else: ax.plot([a[0],b[0]],[a[1],b[1]],'-',color=c,lw=0.8)
            a=b
        ax.plot([],[],'-',color=c,label=f"{o['tool_id'].upper()}: {o['reason'][:60]}")
    if hold is not None:
        o=j['operations'][2]; m=o['path']['moves'][hold]['to']
        for part in o['holder']:
            q=[(m['z']+v['z'],m['r']+v['r']) for v in part]
            ax.add_patch(P(q,closed=True,fill=False,ec='k',lw=0.8))
        ax.plot([],[],'k-',lw=0.8,label='SDJCR holder at the valley floor')
    ax.set_xlim(-95,5); ax.set_ylim(0,42); ax.set_aspect('equal'); ax.grid(alpha=.3)
    ax.set_title(title,fontsize=10); ax.legend(fontsize=7,loc='lower left'); ax.set_ylabel('r (mm)')
fig,axs=plt.subplots(2,1,figsize=(12,10),dpi=110)
panel(axs[0],'/tmp/p120.json','/tmp/p120.loop','Before (main): no pocket passes behind the collar at z −24; the contour pass takes up to 12 mm and the holder runs 2.0 mm through 284 mm² of stock (release refused)',122)
panel(axs[1],'/tmp/q120.json','/tmp/p120.loop','After: pockets roughed level by level from above; holder and rapids clear (gate passes)',None)
axs[1].set_xlabel('z (mm)')
fig.tight_layout(); fig.savefig(sys.argv[1]); print(sys.argv[1])
