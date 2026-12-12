#!/usr/bin/env python3
"""oracle2.py prog.ngc "loop" [tol] -> nose-circle gouge check, independent of IntuiCAM.
Tool tip -> nose centre per LinuxCNC interp_queue.cc latheorigin_x/z (orientation, radius from the
tool comment '(Tn ... - r0.4 orientation 2)'); reports any G0/G1 point whose nose circle enters the part."""
import sys,re,math
from shapely.geometry import Polygon,Point
prog,loop=sys.argv[1],sys.argv[2]; tol=float(sys.argv[3]) if len(sys.argv)>3 else 0.005
poly=Polygon([tuple(map(float,p.split(','))) for p in loop.split()]).buffer(0)
OFF={1:(1,-1),2:(1,1),3:(-1,1),4:(-1,-1),5:(0,-1),6:(1,0),7:(0,1),8:(-1,0),0:(0,0),9:(0,0)}
x=z=None; mode=0; ln=0; bad=[]; r=0; o=0; tool='?'
for line in open(prog):
    ln+=1
    c=re.search(r'\((T\d+) .* - R?r?([\d.]+) ORIENTATION (\d)\)',line,re.I)
    if c: tool=c.group(1); r=float(c.group(2)); o=int(c.group(3))
    s=re.sub(r'\(.*?\)','',line).upper().strip()
    if not s: continue
    for g in re.findall(r'G0*(\d+)',s):
        if g in('0','1','2','3'): mode=int(g)
    m=dict((k,float(v)) for k,v in re.findall(r'([XZ])(-?\d*\.?\d+)',s))
    if not m or re.search(r'G(28|30|53|10)\b',s): continue
    nx=m.get('X',x*2 if x is not None else None); nz=m.get('Z',z)
    if nx is None or nz is None: x=nx/2 if nx is not None else None; z=nz; continue
    nx/=2
    if x is not None and z is not None and mode in (0,1):
        L=math.hypot(nx-x,nz-z); n=max(2,int(L/0.02)); worst=-1
        ox,oz=OFF.get(o,(0,0))
        for i in range(n+1):
            t=i/n; cx=x+(nx-x)*t+ox*r; cz=z+(nz-z)*t+oz*r
            P=Point(cz,abs(cx)); d=poly.boundary.distance(P)
            pen = r+d if poly.contains(P) else r-d
            worst=max(worst,pen)
        if worst>tol: bad.append(f"line {ln} {tool} {'RAPID' if mode==0 else 'FEED'} nose {worst:.4f} mm into the part: {line.strip()}")
    x,z=nx,nz
print('\n'.join(bad[:30]) if bad else 'ok')
