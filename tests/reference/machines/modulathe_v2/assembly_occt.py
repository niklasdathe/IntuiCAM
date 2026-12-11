"""Reference values (Open CASCADE via OCP, offline): the parts of ModuLathe v2 that
`intuicam-io`'s native B-rep machine model stands for, placed by the upstream FreeCAD
assembly `v2/freecad/Assembly.FCStd` (MIT, see LICENSE). Usage:

    python assembly_occt.py <dir with the upstream v2/freecad/*.FCStd> > assembly_occt.json

Per part: volume, area, centroid and box in the assembly's frame. A link shows its
linked body's shape (stored in the body's own placement) moved by the link's
`Placement`, so the shape is first brought back by the inverse of the body's own
`Placement` (non-identity for MiddlePlate, TopPlate and Toolpost60). The spindle's
axial section and the head's section through the plane x = 0 are included too.
"""
import io, json, math, re, sys, zipfile
from OCP.BRepTools import BRepTools
from OCP.BRep import BRep_Builder
from OCP.TopoDS import TopoDS_Shape, TopoDS
from OCP.GProp import GProp_GProps
from OCP.BRepGProp import BRepGProp
from OCP.Bnd import Bnd_Box
from OCP.BRepBndLib import BRepBndLib
from OCP.BRepBuilderAPI import BRepBuilderAPI_MakeFace, BRepBuilderAPI_Transform
from OCP.BRepExtrema import BRepExtrema_DistShapeShape
from OCP.BRepAlgoAPI import BRepAlgoAPI_Section
from OCP.BRepAdaptor import BRepAdaptor_Curve
from OCP.TopExp import TopExp_Explorer
from OCP.TopAbs import TopAbs_EDGE
from OCP.gp import gp_Pln, gp_Pnt, gp_Dir, gp_Trsf, gp_Quaternion, gp_Vec

# (assembly link object, FCStd file, linked body)
PARTS = [
    ("Head", "Head", "Body"),
    ("Bed780", "Bed", "Body"),
    ("MiddlePlate", "MiddlePlate", "Body021"),
    ("TopPlate", "TopPlate", "Body026"),
    ("Toolpost60", "Toolpost60", "Body039"),
    ("Spindle125_50_45", "Spindle125-50-45", "Body"),
    ("TailstockPlate", "TailstockPlate", "Body"),
    ("Tailstock100", "Tailstock100", "Body"),
]


def placement(xml, obj, prop):
    od = xml.split("<ObjectData")[1]
    m = re.search(r'<Object name="%s"[^>]*>(.*?)</Object>' % re.escape(obj), od, re.S)
    p = re.search(r'<Property name="%s"[^>]*>\s*<PropertyPlacement ([^/]*)/>' % prop, m.group(1))
    a = dict(re.findall(r'(\w+)="([^"]*)"', p.group(1)))
    f = lambda k: float(a[k])
    return (f("Px"), f("Py"), f("Pz")), (f("Q0"), f("Q1"), f("Q2"), f("Q3"))


def trsf(p, q):
    t = gp_Trsf()
    t.SetRotation(gp_Quaternion(*q))
    t.SetTranslationPart(gp_Vec(*p))
    return t


def exact_box(s):
    b = Bnd_Box(); BRepBndLib.AddOptimal_s(s, b, False, False)
    lo, hi = b.CornerMin(), b.CornerMax()
    lo, hi = [lo.X(), lo.Y(), lo.Z()], [hi.X(), hi.Y(), hi.Z()]
    for k in range(3):
        for side, sign in ((lo, -1.0), (hi, 1.0)):
            at = side[k] + sign * 10.0
            o = [0.0] * 3; o[k] = at; d = [0.0] * 3; d[k] = 1.0
            pl = BRepBuilderAPI_MakeFace(gp_Pln(gp_Pnt(*o), gp_Dir(*d)), -1e5, 1e5, -1e5, 1e5).Face()
            side[k] = at - sign * BRepExtrema_DistShapeShape(s, pl).Value()
    return lo, hi


def section(s, normal, keep):
    sec = BRepAlgoAPI_Section(s, gp_Pln(gp_Pnt(0, 0, 0), gp_Dir(*normal))); sec.Build()
    e = TopExp_Explorer(sec.Shape(), TopAbs_EDGE); out = []
    while e.More():
        c = BRepAdaptor_Curve(TopoDS.Edge(e.Current()))
        u0, u1 = c.FirstParameter(), c.LastParameter()
        a, b = c.Value(u0), c.Value(u1)
        seg = keep(a, b)
        if seg: out.append(seg)
        e.Next()
    return sorted(out)


def main(d):
    asm = zipfile.ZipFile(d + "/Assembly.FCStd").read("Document.xml").decode()
    parts, shapes = [], {}
    for obj, f, body in PARTS:
        z = zipfile.ZipFile("%s/%s.FCStd" % (d, f))
        doc = z.read("Document.xml").decode()
        s = TopoDS_Shape()
        tmp = "/tmp/_%s.brp" % body
        open(tmp, "wb").write(z.read("%s.Shape.brp" % body))
        BRepTools.Read_s(s, tmp, BRep_Builder())
        (bp, bq), (lp, lq) = placement(doc, body, "Placement"), placement(asm, obj, "Placement")
        s = BRepBuilderAPI_Transform(s, trsf(bp, bq).Inverted(), True).Shape()
        s = BRepBuilderAPI_Transform(s, trsf(lp, lq), True).Shape()
        shapes[obj] = s
        g = GProp_GProps(); BRepGProp.VolumeProperties_s(s, g); c = g.CentreOfMass()
        a = GProp_GProps(); BRepGProp.SurfaceProperties_s(s, a)
        lo, hi = exact_box(s)
        parts.append({"link": obj, "file": f + ".FCStd", "body": body, "body_placement": [bp, bq],
                      "link_placement": [lp, lq], "volume": g.Mass(), "area": a.Mass(),
                      "centroid": [c.X(), c.Y(), c.Z()], "min": lo, "max": hi})
    # spindle: axial section of the body in its own file (axis along x, front at 0): (x, r)
    sp = TopoDS_Shape()
    z = zipfile.ZipFile(d + "/Spindle125-50-45.FCStd")
    open("/tmp/_sp.brp", "wb").write(z.read("Body.Shape.brp"))
    BRepTools.Read_s(sp, "/tmp/_sp.brp", BRep_Builder())
    # the spindle's own axis is x; the plane z = 0 holds it, edges with y >= 0 are the section
    spindle = section(sp, (0, 0, 1), lambda a, b: ((round(a.X(), 3), round(a.Y(), 3)), (round(b.X(), 3), round(b.Y(), 3)))
                      if a.Y() >= -1e-9 and b.Y() >= -1e-9 else None)
    # head: section by x = 0 (plane YZ), within 75 mm of the spindle axis (y = 15), as (z, y)
    head = section(shapes["Head"], (1, 0, 0), lambda a, b: ((round(a.Z(), 3), round(a.Y(), 3)), (round(b.Z(), 3), round(b.Y(), 3)))
                   if abs(a.Y() - 15) < 75 and abs(b.Y() - 15) < 75 else None)
    print(json.dumps({"reader": "Open CASCADE (OCP %s) BRepTools / GProp" % __import__("OCP").__version__,
                      "frame": "FreeCAD Assembly.FCStd: spindle axis along z through (x, y) = (0, 15), tailstock towards -z",
                      "parts": parts, "spindle_section_x_r": spindle, "head_section_z_y": head}, indent=1))


main(sys.argv[1])
