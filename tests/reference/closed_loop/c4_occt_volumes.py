# Open CASCADE volume of the part cut from each recorded C4 run (closed-loop phase C4,
# docs/plans/closed-loop-verification.md). Revolves the simulated (z, r) section that
# `cargo test -p intuicam-project --test closed_loop_part` writes with INTUICAM_C4_DUMP=<dir>
# about the Z axis with BRepPrimAPI_MakeRevol and measures it with BRepGProp, an
# implementation independent of IntuiCAM's Pappus sum.
# Usage: python3 c4_occt_volumes.py <dump dir> > c4_occt_volumes.json
import json, os, sys
import OCP
from OCP.gp import gp_Pnt, gp_Ax1, gp_Dir
from OCP.BRepBuilderAPI import BRepBuilderAPI_MakePolygon, BRepBuilderAPI_MakeFace
from OCP.BRepPrimAPI import BRepPrimAPI_MakeRevol
from OCP.GProp import GProp_GProps
from OCP.BRepGProp import BRepGProp

def wire(ring):
    mp = BRepBuilderAPI_MakePolygon()
    pts = [p for i, p in enumerate(ring) if i == 0 or p != ring[i - 1]]
    if pts[0] == pts[-1]:
        pts = pts[:-1]
    for z, r in pts:
        mp.Add(gp_Pnt(r, 0.0, z))  # the (x, z) half plane, y = 0
    mp.Close()
    return mp.Wire()

out = {"occt": OCP.__version__ if hasattr(OCP, "__version__") else "cadquery-ocp", "volumes_mm3": {}}
d = sys.argv[1]
for name in sorted(os.listdir(d)):
    if not name.endswith(".json"):
        continue
    j = json.load(open(os.path.join(d, name)))
    total = 0.0
    for poly in j["polygons"]:
        mf = BRepBuilderAPI_MakeFace(wire(poly[0]), True)
        for hole in poly[1:]:
            w = wire(hole)
            w.Reverse()
            mf.Add(w)
        solid = BRepPrimAPI_MakeRevol(mf.Face(), gp_Ax1(gp_Pnt(0, 0, 0), gp_Dir(0, 0, 1))).Shape()
        g = GProp_GProps()
        BRepGProp.VolumeProperties_s(solid, g, 1e-9)  # adaptive, relative error 1e-9
        total += abs(g.Mass())
    out["volumes_mm3"][name[:-5]] = total
print(json.dumps(out, indent=1))
