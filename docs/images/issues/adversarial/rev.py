#!/usr/bin/env python3
"""Write a binary STL of a body of revolution about the Z axis.
Usage: rev.py out.stl "z0,r0 z1,r1 ..." [segments]
Profile is the outer (z,r) polyline from one axis point to another (r=0 at ends added)."""
import sys, struct, math
out=sys.argv[1]; pts=[tuple(map(float,p.split(','))) for p in sys.argv[2].split()]
n=int(sys.argv[3]) if len(sys.argv)>3 else 128
if pts[0][1]!=0: pts=[(pts[0][0],0.0)]+pts
if pts[-1][1]!=0: pts=pts+[(pts[-1][0],0.0)]
tris=[]
def P(z,r,a): return (r*math.cos(a), r*math.sin(a), z)
for i in range(len(pts)-1):
    (z0,r0),(z1,r1)=pts[i],pts[i+1]
    for k in range(n):
        a0=2*math.pi*k/n; a1=2*math.pi*(k+1)/n
        A=P(z0,r0,a0);B=P(z0,r0,a1);C=P(z1,r1,a1);D=P(z1,r1,a0)
        if r0>0: tris.append((A,C,B) if True else None)
        if r1>0: tris.append((A,D,C))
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
print(len(tris),"triangles")
