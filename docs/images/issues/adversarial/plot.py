#!/usr/bin/env python3
"""plot.py prog.ngc out.png "z,r z,r ..."(part loop) [title] [xlim z0,z1] [ylim r0,r1]
Draws the part's half section (r>=0 up) and the programmed tool-tip path: X diameter, rapids dashed red, feeds blue."""
import sys,re,math
import matplotlib; matplotlib.use('Agg'); import matplotlib.pyplot as plt
prog,out,loop=sys.argv[1],sys.argv[2],sys.argv[3]
title=sys.argv[4] if len(sys.argv)>4 else prog
pts=[tuple(map(float,p.split(','))) for p in loop.split()]
fig,ax=plt.subplots(figsize=(12,6),dpi=110)
P=pts+[pts[0]]
import os
sr=os.environ.get('STOCK_R')
if sr:
    sr=float(sr); ax.fill([-70,10,10,-70],[0,0,sr,sr],color='#f4d58d',alpha=.6,label=f'bar stock (r {sr:g})')
ax.fill([p[0] for p in P],[p[1] for p in P],color='#888',alpha=.7,label='part (model)')
x=z=None; mode=0; segs=[]
for line in open(prog):
    s=re.sub(r'\(.*?\)','',line).upper().strip()
    if not s or s.startswith('%') : continue
    for g in re.findall(r'G0*(\d+)',s):
        if g in('0','1','2','3'): mode=int(g)
    m=dict((k,float(v)) for k,v in re.findall(r'([XZIK])(-?\d*\.?\d+)',s))
    if 'X' in m or 'Z' in m:
        nx=m.get('X',x*2 if x is not None else None); nz=m.get('Z',z)
        nx=nx/2 if nx is not None else None
        if x is not None and z is not None and nx is not None and nz is not None:
            segs.append((mode,(z,x),(nz,nx),m))
        x,z=nx,nz
for mode,a,b,m in segs:
    if mode==0: ax.plot([a[0],b[0]],[a[1],b[1]],'r--',lw=0.7)
    elif mode==1: ax.plot([a[0],b[0]],[a[1],b[1]],'b-',lw=0.9)
    else:
        cz=a[0]+m.get('K',0); cx=a[1]+m.get('I',0)/1.0
        # I is radius-mode increment in G7? LinuxCNC: I in radius; Fanuc: I radius too
        r=math.hypot(a[0]-cz,a[1]-cx); t0=math.atan2(a[1]-cx,a[0]-cz); t1=math.atan2(b[1]-cx,b[0]-cz)
        # G2 clockwise in Z-X view (X up): with X up and Z right, G2 is CW
        if mode==2:
            while t1>t0: t1-=2*math.pi
        else:
            while t1<t0: t1+=2*math.pi
        n=30; ax.plot([cz+r*math.cos(t0+(t1-t0)*i/n) for i in range(n+1)],[cx+r*math.sin(t0+(t1-t0)*i/n) for i in range(n+1)],'g-',lw=0.9)
ax.axhline(0,color='k',lw=0.6,ls='-.')
ax.plot([],[],'r--',label='rapid G0'); ax.plot([],[],'b-',label='feed G1'); ax.plot([],[],'g-',label='arc G2/G3')
if len(sys.argv)>5 and sys.argv[5]: ax.set_xlim(*map(float,sys.argv[5].split(',')))
if len(sys.argv)>6 and sys.argv[6]: ax.set_ylim(*map(float,sys.argv[6].split(',')))
ax.set_aspect('equal',adjustable='box' if len(sys.argv)>5 else 'datalim'); ax.grid(alpha=.3)
ax.set_xlabel('Z (mm)'); ax.set_ylabel('X/2 = radius (mm)'); ax.set_title(title,fontsize=10); ax.legend(loc='upper right',fontsize=8)
fig.tight_layout(); fig.savefig(out); print(out)
