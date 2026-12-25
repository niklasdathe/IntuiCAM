# Writes tests/reference/step/drilled_shoulder_occt.step and its volume and area: a turned shaft,
# Ø30 x 20 and Ø18 x 25 mm, every edge rounded with R1.5, with a Ø6 hole across it at the shoulder.
# Built, rounded, drilled, measured and written by Open CASCADE (pip install cadquery-ocp). The hole
# meets the round of the shoulder and both cylinders in edges that have no exact form on the faces.
import json
from OCP.gp import gp_Ax2, gp_Dir, gp_Pnt
from OCP.BRepPrimAPI import BRepPrimAPI_MakeCylinder
from OCP.BRepAlgoAPI import BRepAlgoAPI_Cut, BRepAlgoAPI_Fuse
from OCP.BRepFilletAPI import BRepFilletAPI_MakeFillet
from OCP.BRepGProp import BRepGProp
from OCP.GProp import GProp_GProps
from OCP.STEPControl import STEPControl_AsIs, STEPControl_Writer
from OCP.TopAbs import TopAbs_EDGE
from OCP.TopExp import TopExp_Explorer
from OCP.TopoDS import TopoDS

static = lambda c, n: getattr(c, n + "_s", None) or getattr(c, n)      # older bindings add _s
cyl = lambda o, d, r, h: BRepPrimAPI_MakeCylinder(gp_Ax2(gp_Pnt(*o), gp_Dir(*d)), r, h).Shape()
shaft = BRepAlgoAPI_Fuse(cyl((0, 0, 0), (0, 0, 1), 15, 20), cyl((0, 0, 20), (0, 0, 1), 9, 25)).Shape()
fillet, seen, it = BRepFilletAPI_MakeFillet(shaft), [], TopExp_Explorer(shaft, TopAbs_EDGE)
while it.More():
    e = static(TopoDS, "Edge")(it.Current())
    if not any(e.IsSame(q) for q in seen):
        seen.append(e)
        try:
            fillet.Add(1.5, e)
        except Exception:                                              # the seams of the cylinders
            pass
    it.Next()
part = BRepAlgoAPI_Cut(fillet.Shape(), cyl((-20, 0, 20), (1, 0, 0), 3, 40)).Shape()
v, a = GProp_GProps(), GProp_GProps()
static(BRepGProp, "VolumeProperties")(part, v), static(BRepGProp, "SurfaceProperties")(part, a)
json.dump({"volume_mm3": round(v.Mass(), 2), "area_mm2": round(a.Mass(), 2)}, open("drilled_shoulder_occt.json", "w"))
w = STEPControl_Writer(); w.Transfer(part, STEPControl_AsIs); assert w.Write("drilled_shoulder_occt.step") == 1
