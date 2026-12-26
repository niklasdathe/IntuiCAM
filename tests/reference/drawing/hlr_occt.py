# Views of a turned STEP solid by Open CASCADE's hidden-line removal (HLRBRep_Algo), as an
# independent reference for intuicam-drawing. The part is turned about world z.
# Usage: hlr_occt.py in.step out.json
#
# Seen square to the axis (from world -y, z to the right, x up):
#   outside        the solid,
#   half_section   the solid without the quarter in front of and under the axis.
# For each: visible and hidden sharp edges and outlines (not the smooth ones and not the
# seams), every edge as points [z, x]: its two ends if it is straight, else 129 along it.
import json, sys
import OCP
from OCP.STEPControl import STEPControl_Reader
from OCP.HLRBRep import HLRBRep_Algo, HLRBRep_HLRToShape
from OCP.HLRAlgo import HLRAlgo_Projector
from OCP.gp import gp_Ax2, gp_Pnt, gp_Dir
from OCP.BRepPrimAPI import BRepPrimAPI_MakeBox
from OCP.BRepAlgoAPI import BRepAlgoAPI_Cut
from OCP.BRepLib import BRepLib
from OCP.BRepAdaptor import BRepAdaptor_Curve
from OCP.TopExp import TopExp_Explorer
from OCP.TopAbs import TopAbs_EDGE
from OCP.TopoDS import TopoDS

src, dst = sys.argv[1], sys.argv[2]
rd = STEPControl_Reader()
assert rd.ReadFile(src) == 1 and rd.TransferRoots() > 0
solid = rd.OneShape()

def edges(compound):
    out = []
    if compound is None or compound.IsNull():
        return out
    BRepLib.BuildCurves3d_s(compound)
    ex = TopExp_Explorer(compound, TopAbs_EDGE)
    while ex.More():
        c = BRepAdaptor_Curve(TopoDS.Edge(ex.Current()))
        a, b = c.FirstParameter(), c.LastParameter()
        pts = [c.Value(a + (b - a) * i / 128) for i in range(129)]
        pts = [[round(p.X(), 9) + 0.0, round(p.Y(), 9) + 0.0] for p in pts]
        (x0, y0), (x1, y1) = pts[0], pts[-1]
        l = ((x1 - x0) ** 2 + (y1 - y0) ** 2) ** 0.5
        off = max(abs((p[0] - x0) * (y1 - y0) - (p[1] - y0) * (x1 - x0)) for p in pts)
        if l > 1e-7:
            out.append([pts[0], pts[-1]] if off / l < 1e-9 else pts)
        ex.Next()
    return out

def view(shape):
    # looking along +y: the view's normal points to the viewer (-y), its x axis is world z
    algo = HLRBRep_Algo()
    algo.Add(shape)
    algo.Projector(HLRAlgo_Projector(gp_Ax2(gp_Pnt(0, 0, 0), gp_Dir(0, -1, 0), gp_Dir(0, 0, 1))))
    algo.Update()
    algo.Hide()
    r = HLRBRep_HLRToShape(algo)
    return {
        "visible": edges(r.VCompound()) + edges(r.OutLineVCompound()),
        "hidden": edges(r.HCompound()) + edges(r.OutLineHCompound()),
    }

big = 1000.0
# the view's y axis: normal x (view x) = (-y) x z = -x, so up on the view is world -x
quarter = BRepPrimAPI_MakeBox(gp_Pnt(0, -big, -big), gp_Pnt(big, 0, big)).Shape()
cut = BRepAlgoAPI_Cut(solid, quarter)
assert cut.IsDone()
json.dump(
    {"occt": OCP.__version__, "source": src.split("/")[-1],
     "outside": view(solid), "half_section": view(cut.Shape())},
    open(dst, "w"), indent=None, separators=(",", ":"),
)
