# Meridian section of a STEP solid by Open CASCADE, as an independent reference for
# intuicam_geom::exact::exact_section. Usage: occt_section.py in.step out.json
# The turning axis is read from the first cylindrical face (else surface of revolution) and put in a canonical frame
# (see below; for these files z = world z); r is the distance from the axis. The solid is cut with a half-plane through the axis (a
# bounded face, BRepAlgoAPI_Section), turned off the faces' seam lines; every resulting
# edge is written as {kind: line|circle, a, b: [z, r], centre/radius for circles}; any
# other edge (a B-spline meridian) as {kind: curve, a, b, points: 201 [z, r] evaluated by
# Open CASCADE at equal parameter steps}. The solid's volume (BRepGProp) is written too.
import sys, json, math
from OCP.STEPControl import STEPControl_Reader
from OCP.TopExp import TopExp_Explorer
from OCP.TopAbs import TopAbs_FACE, TopAbs_EDGE
from OCP.TopoDS import TopoDS
from OCP.BRepAdaptor import BRepAdaptor_Surface, BRepAdaptor_Curve
from OCP.GeomAbs import GeomAbs_Cylinder, GeomAbs_Line, GeomAbs_Circle, GeomAbs_SurfaceOfRevolution
from OCP.gp import gp_Pln, gp_Pnt, gp_Dir, gp_Ax3
from OCP.BRepBuilderAPI import BRepBuilderAPI_MakeFace
from OCP.BRepAlgoAPI import BRepAlgoAPI_Section
from OCP.Interface import Interface_Static
import OCP

src, dst = sys.argv[1], sys.argv[2]
rd = STEPControl_Reader()
assert rd.ReadFile(src) == 1 and rd.TransferRoots() > 0
shape = rd.OneShape()

ax = None
ex = TopExp_Explorer(shape, TopAbs_FACE)
while ex.More() and ax is None:
    s = BRepAdaptor_Surface(TopoDS.Face(ex.Current()))
    if s.GetType() == GeomAbs_Cylinder:
        ax = s.Cylinder().Axis()
    ex.Next()
ex = TopExp_Explorer(shape, TopAbs_FACE)
while ex.More() and ax is None:  # else a surface of revolution's axis
    s = BRepAdaptor_Surface(TopoDS.Face(ex.Current()))
    if s.GetType() == GeomAbs_SurfaceOfRevolution:
        ax = s.AxeOfRevolution()
    ex.Next()
assert ax is not None, "no cylindrical face or surface of revolution to take the axis from"
O = ax.Location(); D = ax.Direction()
d = (D.X(), D.Y(), D.Z())
# canonical frame: direction with its dominant component positive, origin = the axis point
# nearest the world origin, so z is the world coordinate for an axis along a world axis
k = max(range(3), key=lambda i: abs(d[i]))
if d[k] < 0: d = tuple(-x for x in d)
dl = (O.X()*d[0] + O.Y()*d[1] + O.Z()*d[2])
o = (O.X()-dl*d[0], O.Y()-dl*d[1], O.Z()-dl*d[2])
d = tuple(0.0 if x == 0 else x for x in d); o = tuple(0.0 if x == 0 else x for x in o)
# radial direction u, rotated 0.37 rad off any seam; v = d
helper = (1, 0, 0) if abs(d[0]) < 0.9 else (0, 1, 0)
def cross(a, b): return (a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0])
def dot(a, b): return sum(x*y for x, y in zip(a, b))
e1 = cross(d, helper); n = math.sqrt(dot(e1, e1)); e1 = tuple(x/n for x in e1)
e2 = cross(d, e1)
t = 0.37
u = tuple(math.cos(t)*a + math.sin(t)*b for a, b in zip(e1, e2))
nrm = cross(u, d)  # plane normal; plane spanned by u (radial) and d (axis)
pl = gp_Pln(gp_Ax3(gp_Pnt(*o), gp_Dir(*nrm), gp_Dir(*u)))
big = 1000.0
half = BRepBuilderAPI_MakeFace(pl, 0.0, big, -big, big).Face()  # u in [0, big]: r >= 0 side
sec = BRepAlgoAPI_Section(shape, half)
sec.Build(); assert sec.IsDone()

def zr(p):
    v = (p.X()-o[0], p.Y()-o[1], p.Z()-o[2])
    z = dot(v, d)
    perp = tuple(a - z*b for a, b in zip(v, d))
    return [z, math.copysign(math.sqrt(dot(perp, perp)), dot(perp, u))]

edges = []
ex = TopExp_Explorer(sec.Shape(), TopAbs_EDGE)
while ex.More():
    c = BRepAdaptor_Curve(TopoDS.Edge(ex.Current()))
    a, b = zr(c.Value(c.FirstParameter())), zr(c.Value(c.LastParameter()))
    if c.GetType() == GeomAbs_Line:
        edges.append({"kind": "line", "a": a, "b": b})
    elif c.GetType() == GeomAbs_Circle:
        ci = c.Circle()
        edges.append({"kind": "circle", "a": a, "b": b,
                      "centre": zr(ci.Location()), "radius": ci.Radius()})
    else:
        t0, t1 = c.FirstParameter(), c.LastParameter()
        edges.append({"kind": "curve", "a": a, "b": b,
                      "points": [zr(c.Value(t0 + (t1 - t0) * i / 200)) for i in range(201)]})
    ex.Next()
from OCP.GProp import GProp_GProps
from OCP.BRepGProp import BRepGProp
props = GProp_GProps(); BRepGProp.VolumeProperties_s(shape, props)
out = {"occt": OCP.__version__, "source": src.split("/")[-1],
       "axis": {"origin": o, "direction": d}, "volume": props.Mass(), "edges": edges}
json.dump(out, open(dst, "w"), indent=1)
print(len(edges), "edges")
