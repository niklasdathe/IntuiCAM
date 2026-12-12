#!/usr/bin/env python3
"""Binary STL of a revolved closed (z,r) loop (any r>=0). Usage: revloop.py out.stl "z,r z,r ..." [seg] [offaxis_x]"""
import sys, struct, math
out=sys.argv[1]; pts=[tuple(map(float,p.split(','))) for p in sys.argv[2].split()]
n=int(sys.argv[3]) if len(sys.argv)>3 else 128
ox=float(sys.argv[4]) if len(sys.argv)>4 else 0.0
# orient loop CCW in (z,r) plane
A=sum(pts[i][0]*pts[(i+1)%len(pts)][1]-pts[(i+1)%len(pts)][0]*pts[i][1] for i in range(len(pts)))
if A<0: pts=pts[::-1]
tris=[]
def P(z,r,a): return (ox+r*math.cos(a), r*math.sin(a), z)
m=len(pts)
for i in range(m):
    (z0,r0),(z1,r1)=pts[i],pts[(i+1)%m]
    for k in range(n):
        a0=2*math.pi*k/n; a1=2*math.pi*(k+1)/n
        a=P(z0,r0,a0);b=P(z0,r0,a1);c=P(z1,r1,a1);d=P(z1,r1,a0)
        if r0>0: tris.append((a,b,c))
        if r1>0: tris.append((a,c,d))
def norm(a,b,c):
    u=[b[i]-a[i] for i in range(3)];v=[c[i]-a[i] for i in range(3)]
    nn=[u[1]*v[2]-u[2]*v[1],u[2]*v[0]-u[0]*v[2],u[0]*v[1]-u[1]*v[0]]
    l=math.sqrt(sum(x*x for x in nn)) or 1;return [x/l for x in nn]
with open(out,'wb') as f:
    f.write(b'\0'*80); f.write(struct.pack('<I',len(tris)))
    for t in tris:
        f.write(struct.pack('<3f',*norm(*t)))
        for p in t: f.write(struct.pack('<3f',*p))
        f.write(b'\0\0')
