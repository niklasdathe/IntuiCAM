# Writes grooved_sleeve_occt.step: a turned part that shows every case of the drawing's view,
# built and written by Open CASCADE (BRepPrimAPI_MakeRevol, STEPControl_Writer), turned about
# world z. Section (z, r), front face at z = 0:
#   stepped bore through the part (R4 at the back, R7 in front) with a recess (R9) in it,
#   a groove in the front face (r 11 to 13, 3 deep), a chamfer 1 x 45 deg on the front,
#   a round groove (R2, 1 deep) in the shaft, a concave fillet R3 at the shoulder,
#   a convex roundover R2 on the flange, a cone at the back.
# Usage: write_sleeve.py out.step
import math, sys
from OCP.gp import gp_Pnt, gp_Ax2, gp_Dir, gp_Circ, gp_Ax1
from OCP.BRepBuilderAPI import BRepBuilderAPI_MakeEdge, BRepBuilderAPI_MakeWire, BRepBuilderAPI_MakeFace
from OCP.BRepPrimAPI import BRepPrimAPI_MakeRevol
from OCP.STEPControl import STEPControl_Writer, STEPControl_AsIs

P = lambda z, r: gp_Pnt(r, 0, z)
S = math.sqrt(0.5)
W = math.sqrt(3)
# (z, r) corners; an arc is given by a point it passes through
path = [
    ((0, 7), None), ((0, 11), None), ((-3, 11), None), ((-3, 13), None), ((0, 13), None),
    ((0, 15), None), ((-1, 16), None), ((-12 + W, 16), None),
    ((-12 - W, 16), (-12, 15)),                 # round groove R2 about (-12, 17)
    ((-22, 16), None),
    ((-25, 19), (-22 - 3 * S, 19 - 3 * S)),     # concave fillet R3 about (-22, 19)
    ((-25, 22), None),
    ((-27, 24), (-27 + 2 * S, 22 + 2 * S)),     # roundover R2 about (-27, 22)
    ((-35, 24), None), ((-35, 18), None), ((-45, 14), None), ((-45, 4), None),
    ((-30, 4), None), ((-30, 7), None), ((-20, 7), None), ((-20, 9), None), ((-15, 9), None),
    ((-15, 7), None), ((0, 7), None),
]
from OCP.GC import GC_MakeArcOfCircle
w = BRepBuilderAPI_MakeWire()
for (a, _), (b, via) in zip(path, path[1:]):
    if via is None:
        e = BRepBuilderAPI_MakeEdge(P(*a), P(*b)).Edge()
    else:
        e = BRepBuilderAPI_MakeEdge(GC_MakeArcOfCircle(P(*a), P(*via), P(*b)).Value()).Edge()
    w.Add(e)
face = BRepBuilderAPI_MakeFace(w.Wire()).Face()
solid = BRepPrimAPI_MakeRevol(face, gp_Ax1(gp_Pnt(0, 0, 0), gp_Dir(0, 0, 1))).Shape()
wr = STEPControl_Writer(); wr.Transfer(solid, STEPControl_AsIs); assert wr.Write(sys.argv[1]) == 1
