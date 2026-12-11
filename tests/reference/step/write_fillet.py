# Writes tests/reference/step/fillet_head_occt.step: a Ø20 x 20 mm cylinder with a convex
# R2 fillet on its front edge (Ø16 plane face at z = 0), turned about world z, built and
# written by Open CASCADE (BRepPrimAPI_MakeRevol, STEPControl_Writer, AP214).
# Section (z, r): (0,0)-(0,8), arc about (-2,8) R2 to (-2,10), (-2,10)-(-20,10), (-20,10)-(-20,0).
import math
from OCP.gp import gp_Pnt, gp_Ax2, gp_Dir, gp_Circ, gp_Ax1
from OCP.BRepBuilderAPI import BRepBuilderAPI_MakeEdge, BRepBuilderAPI_MakeWire, BRepBuilderAPI_MakeFace
from OCP.BRepPrimAPI import BRepPrimAPI_MakeRevol
from OCP.STEPControl import STEPControl_Writer, STEPControl_AsIs
P = lambda z, r: gp_Pnt(r, 0, z)
E = lambda a, b: BRepBuilderAPI_MakeEdge(a, b).Edge()
# arc in the xz plane about (x=8, z=-2): from (x=8,z=0) to (x=10,z=-2)
circ = gp_Circ(gp_Ax2(P(-2, 8), gp_Dir(0, 1, 0), gp_Dir(0, 0, 1)), 2.0)
arc = BRepBuilderAPI_MakeEdge(circ, 0.0, math.pi/2).Edge()
w = BRepBuilderAPI_MakeWire()
for e in (E(P(0, 0), P(0, 8)), arc, E(P(-2, 10), P(-20, 10)), E(P(-20, 10), P(-20, 0)), E(P(-20, 0), P(0, 0))):
    w.Add(e)
face = BRepBuilderAPI_MakeFace(w.Wire()).Face()
solid = BRepPrimAPI_MakeRevol(face, gp_Ax1(gp_Pnt(0, 0, 0), gp_Dir(0, 0, 1))).Shape()
wr = STEPControl_Writer(); wr.Transfer(solid, STEPControl_AsIs); assert wr.Write("fillet_head_occt.step") == 1
