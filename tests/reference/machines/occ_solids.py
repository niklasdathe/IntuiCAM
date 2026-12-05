"""Reference values (Open CASCADE 7.8 via OCP, offline): every solid of a STEP file with
its volume, area, centroid and box, in mm, as JSON."""
import sys, json
from OCP.STEPControl import STEPControl_Reader
from OCP.TopExp import TopExp_Explorer
from OCP.TopAbs import TopAbs_SOLID
from OCP.GProp import GProp_GProps
from OCP.BRepGProp import BRepGProp
from OCP.Bnd import Bnd_Box
from OCP.BRepBndLib import BRepBndLib
r = STEPControl_Reader()
assert r.ReadFile(sys.argv[1]) == 1
r.TransferRoots()
shape = r.OneShape()
out = []
ex = TopExp_Explorer(shape, TopAbs_SOLID)
while ex.More():
    s = ex.Current()
    g = GProp_GProps(); BRepGProp.VolumeProperties_s(s, g); c = g.CentreOfMass()
    a = GProp_GProps(); BRepGProp.SurfaceProperties_s(s, a)
    b = Bnd_Box(); BRepBndLib.AddOptimal_s(s, b, False, False)
    lo, hi = b.CornerMin(), b.CornerMax()
    out.append({"volume": g.Mass(), "area": a.Mass(), "centroid": [c.X(), c.Y(), c.Z()],
                "min": [lo.X(), lo.Y(), lo.Z()], "max": [hi.X(), hi.Y(), hi.Z()]})
    ex.Next()
out.sort(key=lambda d: -d["volume"])
print(json.dumps({"reader": "Open CASCADE (OCP %s) STEPControl_Reader" % __import__('OCP').__version__, "solids": out}, indent=1))
