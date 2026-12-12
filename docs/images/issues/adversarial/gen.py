#!/usr/bin/env python3
"""gen.py seed out.stl -> prints the setup-coordinate loop (front at z=0, part in z<=0).
Random turned part: OD segments (steps, tapers, grooves, arcs), optional front bore."""
import sys,random,math,subprocess,os
seed=int(sys.argv[1]); out=sys.argv[2]; R=random.Random(seed)
rmax=R.choice([R.uniform(4,8),R.uniform(8,15),R.uniform(15,30)])
L=R.uniform(0.5,4)*rmax
od=[]; z=0.0; r=R.uniform(0.5,1)*rmax
od.append((0.0,r))
while z>-L+0.3:
    k=R.choice(['cyl','step','taper','groove','arc','cyl'])
    dz=min(R.uniform(0.3,0.3*L+1),L+z)
    if k=='cyl': z-=dz; od.append((z,r))
    elif k=='step': r=max(0.45*rmax,min(rmax,r+R.uniform(-0.5,0.5)*rmax)); od.append((z,r))
    elif k=='taper': z-=dz; r=max(0.45*rmax,min(rmax,r+R.uniform(-0.5,0.5)*rmax)); od.append((z,r))
    elif k=='groove':
        w=min(R.uniform(0.3,5),L+z); d=R.uniform(0.05,0.35)*r
        od.append((z,r-d)); z-=w; od.append((z,r-d)); od.append((z,r))
    elif k=='arc':
        rad=min(dz/2,r*0.9); cz=z-rad; s=R.choice([1,-1])
        for i in range(1,13):
            t=math.pi*i/12; od.append((cz+rad*math.cos(t), r+s*rad*math.sin(t)*R.choice([1,1,0.5])))
        z=cz-rad; od.append((z,r))
z=-L; od.append((z,od[-1][1]))
# remove duplicate/backwards z (keep monotone non-increasing)
clean=[od[0]]
for p in od[1:]:
    if p[0]>clean[-1][0]: p=(clean[-1][0],p[1])
    if abs(p[0]-clean[-1][0])<1e-6 and abs(p[1]-clean[-1][1])<1e-6: continue
    clean.append((max(p[0],-L),max(p[1],0.2)))
inner=[]
if R.random()<0.35:
    rmin=min(p[1] for p in clean)
    br=R.uniform(0.2,0.8)*rmin; bd=R.uniform(0.2,1.0)*L
    if R.random()<0.3: bd=L  # through
    inner=[(-bd,br),(0.0,br)] if bd<L else [(-L,br),(0.0,br)]
loop=[(0.0,inner[-1][1] if inner else 0.0)]+clean+[(-L,inner[0][1] if inner and bd>=L else 0.0)]
if inner and bd<L:
    loop+= [(-bd- br*0.6,0.0)] if True else []
    loop=loop[:-1]+[(-L,0.0)]+[(-bd-br*0.6,0.0),(-bd,br)]
elif inner: pass
s=' '.join(f'{a:.4f},{b:.4f}' for a,b in loop)
subprocess.run([sys.executable,os.path.join(os.path.dirname(__file__),'revloop.py'),out,s,'96'],check=True)
print(s)
