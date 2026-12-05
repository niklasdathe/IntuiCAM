"""Offline reference (Open CASCADE via OCP): radial projection of the Haas chuck body and
jaws about the spindle axis, from triangles sampled densely (every triangle on a
barycentric grid of about 0.05 mm), binned along the model's x (the spindle axis).
Prints per 0.25 mm z-bin the largest and smallest radius of the body and of each jaw."""
import sys, json, numpy as np
from OCP.STEPControl import STEPControl_Reader
from OCP.TopExp import TopExp_Explorer
from OCP.TopAbs import TopAbs_SOLID, TopAbs_FACE
from OCP.GProp import GProp_GProps
from OCP.BRepGProp import BRepGProp
from OCP.BRepMesh import BRepMesh_IncrementalMesh
from OCP.BRep import BRep_Tool
from OCP.TopLoc import TopLoc_Location
from OCP.TopoDS import TopoDS
YC, ZC = 23.95666, 96.61197
r = STEPControl_Reader(); assert r.ReadFile(sys.argv[1]) == 1; r.TransferRoots(); shape = r.OneShape()
STEP = 0.25
def env(s, tip=None):
    """Per z-bin (from x) the smallest and largest radius over triangle edges sampled every
    0.05 mm (the largest radius over a slice of a face lies on its boundary)."""
    BRepMesh_IncrementalMesh(s, 0.005, False, 0.05, True)
    lo, hi = {}, {}
    ex = TopExp_Explorer(s, TopAbs_FACE)
    while ex.More():
        f = TopoDS.Face(ex.Current()); loc = TopLoc_Location(); tri = BRep_Tool.Triangulation_s(f, loc)
        if tri is not None:
            t = loc.Transformation()
            N = np.array([(lambda p: (p.X(), p.Y(), p.Z()))(tri.Node(k).Transformed(t)) for k in range(1, tri.NbNodes() + 1)])
            E = set()
            for k in range(1, tri.NbTriangles() + 1):
                a, b, c = tri.Triangle(k).Get()
                for u, v in ((a, b), (b, c), (c, a)): E.add((min(u, v), max(u, v)))
            E = np.array(sorted(E)) - 1
            A, B = N[E[:, 0]], N[E[:, 1]]
            L = np.linalg.norm(B - A, axis=1); n = np.maximum(1, np.ceil(L / 0.05).astype(int))
            for m in np.unique(n):
                sel = n == m; w = np.linspace(0, 1, m + 1)
                P = (A[sel][:, None, :] + (B[sel] - A[sel])[:, None, :] * w[None, :, None]).reshape(-1, 3)
                k = np.floor(P[:, 0] / STEP).astype(int); rr = np.hypot(P[:, 1] - YC, P[:, 2] - ZC)
                for kk in np.unique(k):
                    q = rr[k == kk]
                    lo[kk] = min(lo.get(kk, 1e9), q.min()); hi[kk] = max(hi.get(kk, -1e9), q.max())
        ex.Next()
    return lo, hi
body, jaws = None, []
ex = TopExp_Explorer(shape, TopAbs_SOLID)
while ex.More():
    s = ex.Current(); g = GProp_GProps(); BRepGProp.VolumeProperties_s(s, g); c = g.CentreOfMass()
    if abs(c.Y() - YC) < 40 and abs(c.Z() - ZC) < 40 and c.X() < 15:
        if abs(g.Mass() - 68245) < 50: body = env(s)
        if abs(g.Mass() - 3900) < 5: jaws.append(env(s))
    ex.Next()
def table(e):
    lo, hi = e
    return {round(k * STEP, 3): [round(lo[k], 3), round(hi[k], 3)] for k in sorted(hi)}
print(json.dumps({"bin": STEP, "keys": "model x at the bin's low end", "body": table(body), "jaws": [table(j) for j in jaws]}))
