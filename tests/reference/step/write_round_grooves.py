# Writes round_grooves_occt.step: a ball knob whose arcs turn half a circle or more, built and
# written by Open CASCADE (BRepPrimAPI_MakeRevol, STEPControl_Writer), turned about world z.
# Section (z, r), front at z = 0:
#   a ball R6 about (-6, 0) down to a neck r 3, a shaft r 10 from z -20 to -44 with
#   a half-round groove R2 about (-27, 10): exactly half a turn,
#   a groove R2 about (-36, 9): 240 degrees, narrower at its mouth than inside.
# Usage: write_round_grooves.py out.step
import math, sys
from OCP.gp import gp_Pnt, gp_Dir, gp_Ax1
from OCP.BRepBuilderAPI import BRepBuilderAPI_MakeEdge, BRepBuilderAPI_MakeWire, BRepBuilderAPI_MakeFace
from OCP.BRepPrimAPI import BRepPrimAPI_MakeRevol
from OCP.GC import GC_MakeArcOfCircle
from OCP.STEPControl import STEPControl_Writer, STEPControl_AsIs

P = lambda z, r: gp_Pnt(r, 0, z)
N, W = math.sqrt(27), math.sqrt(3)
# (z, r) corners; an arc is given by a point it passes through
path = [
    ((0, 0), None), ((-6 - N, 3), (-6, 6)), ((-20, 3), None), ((-20, 10), None),
    ((-25, 10), None), ((-29, 10), (-27, 8)),
    ((-36 + W, 10), None), ((-36 - W, 10), (-36, 7)),
    ((-44, 10), None), ((-44, 0), None), ((0, 0), None),
]
w = BRepBuilderAPI_MakeWire()
for (a, _), (b, via) in zip(path, path[1:]):
    if via is None:
        w.Add(BRepBuilderAPI_MakeEdge(P(*a), P(*b)).Edge())
    else:
        w.Add(BRepBuilderAPI_MakeEdge(GC_MakeArcOfCircle(P(*a), P(*via), P(*b)).Value()).Edge())
face = BRepBuilderAPI_MakeFace(w.Wire()).Face()
solid = BRepPrimAPI_MakeRevol(face, gp_Ax1(gp_Pnt(0, 0, 0), gp_Dir(0, 0, 1))).Shape()
wr = STEPControl_Writer()
wr.Transfer(solid, STEPControl_AsIs)
assert wr.Write(sys.argv[1]) == 1
