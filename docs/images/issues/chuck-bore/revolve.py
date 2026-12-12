import math, sys
# closed (z, r) outline from front axis to back axis, revolved into an ASCII STL (mm)
pts = [(0, 0), (0, 8), (-5, 10), (-5, 25), (-35, 25), (-35, 10), (-65, 10), (-70, 8), (-70, 0)]
n = 128
def P(z, r, a): return (r * math.cos(a), r * math.sin(a), z)
out = ["solid p"]
def tri(a, b, c):
    out.append("facet normal 0 0 0\nouter loop")
    for v in (a, b, c): out.append("vertex %.6f %.6f %.6f" % v)
    out.append("endloop\nendfacet")
for i in range(n):
    a0, a1 = 2 * math.pi * i / n, 2 * math.pi * (i + 1) / n
    for (z0, r0), (z1, r1) in zip(pts, pts[1:]):
        p00, p01, p10, p11 = P(z0, r0, a0), P(z0, r0, a1), P(z1, r1, a0), P(z1, r1, a1)
        if r0 > 0: tri(p00, p10, p01)
        if r1 > 0: tri(p01, p10, p11)
out.append("endsolid p")
open(sys.argv[1], "w").write("\n".join(out))
