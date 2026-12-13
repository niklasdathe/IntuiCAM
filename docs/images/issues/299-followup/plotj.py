#!/usr/bin/env python3
"""plotj.py plan.json part.loop out.png OPS [HOLDER_MOVES] [zlim rlim]: part, paths of operations OPS (comma list) from `intuicam plan --json`, holder outlines at the given moves of the last op."""
import json,sys,subprocess
import matplotlib; matplotlib.use('Agg'); import matplotlib.pyplot as plt
js,loopf,out=sys.argv[1:4]; ops=[int(x) for x in sys.argv[4].split(',')]; hm=[int(x) for x in sys.argv[5].split(',')] if len(sys.argv)>5 and sys.argv[5] else []
xl=sys.argv[6] if len(sys.argv)>6 else None
j=json.load(open(js))
ol=subprocess.run(['python3','orient.py',loopf,js],capture_output=True,text=True).stdout
pts=[tuple(map(float,p.split(','))) for p in ol.split()]
fig,ax=plt.subplots(figsize=(13,6),dpi=110)
P=pts+[pts[0]]; ax.fill([p[0] for p in P],[p[1] for p in P],color='#888',alpha=.7,label='part')
cols=['C0','C1','C2','C3','C4','C5','C6']
for oi in ops:
    o=j['operations'][oi]; p=o['path']; a=(p['start']['z'],p['start']['r'])
    for k,m in enumerate(p['moves']):
        b=(m['to']['z'],m['to']['r'])
        ax.plot([a[0],b[0]],[a[1],b[1]],('--' if m['kind']=='Rapid' else '-'),color=cols[oi],lw=0.7)
        if oi==ops[-1] and k in hm:
            for part in o['holder']:
                q=[(b[0]+v['z'],b[1]+v['r']) for v in part]+[(b[0]+part[0]['z'],b[1]+part[0]['r'])]
                ax.plot([x for x,_ in q],[y for _,y in q],'k-',lw=0.6)
        a=b
    ax.plot([],[],color=cols[oi],label=f"{oi} {o['kind']} {o['tool_id']}")
if xl: ax.set_xlim(*map(float,xl.split(','))); ax.set_ylim(*map(float,sys.argv[7].split(',')))
ax.set_aspect('equal'); ax.grid(alpha=.3); ax.legend(fontsize=7); fig.tight_layout(); fig.savefig(out)
