#!/usr/bin/env python3
"""orient.py loopfile json -> prints the loop in IntuiCAM's setup frame (flipped if the planner flipped it)."""
import sys,json
from shapely.geometry import Polygon,Point
pts=[tuple(map(float,p.split(','))) for p in open(sys.argv[1]).read().split()]
d=json.load(open(sys.argv[2])); sec=[(p['z'],p['r']) for p in d['workpiece']['section']]
L=-min(p[0] for p in pts)
def score(P):
    poly=Polygon(P).buffer(0); return sum(poly.boundary.distance(Point(z,r)) for z,r in sec)
a=pts; b=[(-L-z,r) for z,r in pts]
best=a if score(a)<=score(b) else b
print(' '.join(f'{z:.4f},{r:.4f}' for z,r in best))
