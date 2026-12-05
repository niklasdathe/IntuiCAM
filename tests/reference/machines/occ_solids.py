"""Reference values (Open CASCADE 7.8 via OCP, offline): every solid of a STEP file with
its volume, area, centroid and box, in mm, as JSON. The box is exact: each side is the
distance (BRepExtrema) from the solid to a plane beyond it, since Bnd_Box's optimal box
over a B-spline face may stand a few µm off the geometry."""
import sys, json
from OCP.STEPControl import STEPControl_Reader
from OCP.TopExp import TopExp_Explorer
from OCP.TopAbs import TopAbs_SOLID
from OCP.GProp import GProp_GProps
from OCP.BRepGProp import BRepGProp
from OCP.Bnd import Bnd_Box
from OCP.BRepBndLib import BRepBndLib
from OCP.BRepBuilderAPI import BRepBuilderAPI_MakeFace
from OCP.BRepExtrema import BRepExtrema_DistShapeShape
from OCP.gp import gp_Pln, gp_Pnt, gp_Dir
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
    lo, hi = [lo.X(), lo.Y(), lo.Z()], [hi.X(), hi.Y(), hi.Z()]
    for k in range(3):
        for side, sign in ((lo, -1.0), (hi, 1.0)):
            at = side[k] + sign * 10.0
            o = [0.0, 0.0, 0.0]; o[k] = at; d = [0.0, 0.0, 0.0]; d[k] = 1.0
            plane = BRepBuilderAPI_MakeFace(gp_Pln(gp_Pnt(*o), gp_Dir(*d)), -1e5, 1e5, -1e5, 1e5).Face()
            side[k] = at - sign * BRepExtrema_DistShapeShape(s, plane).Value()
    out.append({"volume": g.Mass(), "area": a.Mass(), "centroid": [c.X(), c.Y(), c.Z()],
                "min": lo, "max": hi})
    ex.Next()
out.sort(key=lambda d: -d["volume"])
print(json.dumps({"reader": "Open CASCADE (OCP %s) STEPControl_Reader" % __import__('OCP').__version__, "solids": out}, indent=1))
