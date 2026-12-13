# Writes three turned parts whose curved face is a SURFACE_OF_REVOLUTION of a B-spline, built
# and written by Open CASCADE (BRepPrimAPI_MakeRevol, STEPControl_Writer, AP214), about world z.
# Profiles are drawn in the xz plane as (z, r) -> (x = r, z):
#  spline_knob_occt.step  : (0,0)-(0,10), (0,10)-(-20,10), cubic B-spline through
#                           (-20,10) (-25,9.5) (-30,7.5) (-35,6), (-35,6)-(-50,6), (-50,6)-(-50,0)
#  poly_spline_occt.step  : (0,0)-(0,8), degree-1 B-spline (8,0) (8,-10) (12,-14) (12,-30)
#                           as one edge [(z, r): (0,8) (-10,8) (-14,12) (-30,12)], (-30,12)-(-30,0)
#  nurbs_ellipse_occt.step: (0,0)-(0,7), a quarter ellipse about (z,r) = (-4,7), semi-axes 4
#                           along z and 3 along r, from (0,7) to (-4,10), converted to a
#                           rational B-spline (GeomConvert), (-4,10)-(-25,10), (-25,10)-(-25,0)
import math, sys
from OCP.gp import gp_Pnt, gp_Ax1, gp_Ax2, gp_Dir, gp_Circ
from OCP.OCP.collections import Array1_gp_Pnt, Array1_double, Array1_int
from OCP.GeomAPI import GeomAPI_PointsToBSpline
from OCP.Geom import Geom_BSplineCurve, Geom_TrimmedCurve, Geom_Ellipse
from OCP.GeomConvert import GeomConvert
from OCP.BRepBuilderAPI import BRepBuilderAPI_MakeEdge, BRepBuilderAPI_MakeWire, BRepBuilderAPI_MakeFace
from OCP.BRepPrimAPI import BRepPrimAPI_MakeRevol
from OCP.STEPControl import STEPControl_Writer, STEPControl_AsIs

P = lambda z, r: gp_Pnt(r, 0, z)
E = lambda a, b: BRepBuilderAPI_MakeEdge(P(*a), P(*b)).Edge()

def pts(zr):
    a = Array1_gp_Pnt(1, len(zr))
    for i, (z, r) in enumerate(zr):
        a.SetValue(i + 1, P(z, r))
    return a

def solid(edges):
    w = BRepBuilderAPI_MakeWire()
    for e in edges:
        w.Add(e)
    f = BRepBuilderAPI_MakeFace(w.Wire()).Face()
    return BRepPrimAPI_MakeRevol(f, gp_Ax1(gp_Pnt(0, 0, 0), gp_Dir(0, 0, 1))).Shape()

def write(shape, name):
    wr = STEPControl_Writer()
    wr.Transfer(shape, STEPControl_AsIs)
    assert wr.Write(name) == 1

cubic = GeomAPI_PointsToBSpline(pts([(-20, 10), (-25, 9.5), (-30, 7.5), (-35, 6)]), 3, 3).Curve()
write(solid([E((0, 0), (0, 10)), E((0, 10), (-20, 10)), BRepBuilderAPI_MakeEdge(cubic).Edge(),
             E((-35, 6), (-50, 6)), E((-50, 6), (-50, 0)), E((-50, 0), (0, 0))]),
      "spline_knob_occt.step")

k, m = Array1_double(1, 4), Array1_int(1, 4)
for i in range(4):
    k.SetValue(i + 1, float(i)); m.SetValue(i + 1, 2 if i in (0, 3) else 1)
poly = Geom_BSplineCurve(pts([(0, 8), (-10, 8), (-14, 12), (-30, 12)]), k, m, 1)
write(solid([E((0, 0), (0, 8)), BRepBuilderAPI_MakeEdge(poly).Edge(),
             E((-30, 12), (-30, 0)), E((-30, 0), (0, 0))]),
      "poly_spline_occt.step")

# ellipse in the xz plane about (x=7, z=-4): 4 cos t along +z, 3 sin t along +x (N x X)
ell = Geom_Ellipse(gp_Ax2(P(-4, 7), gp_Dir(0, 1, 0), gp_Dir(0, 0, 1)), 4.0, 3.0)
arc = GeomConvert.CurveToBSplineCurve_s(Geom_TrimmedCurve(ell, 0.0, math.pi / 2))
assert arc.IsRational()
write(solid([E((0, 0), (0, 7)), BRepBuilderAPI_MakeEdge(arc).Edge(), E((-4, 10), (-25, 10)),
             E((-25, 10), (-25, 0)), E((-25, 0), (0, 0))]),
      "nurbs_ellipse_occt.step")
