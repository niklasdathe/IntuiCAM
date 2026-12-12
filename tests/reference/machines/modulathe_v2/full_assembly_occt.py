"""Offline extraction (Open CASCADE via OCP) of the complete ModuLathe v2 assembly.

    python -I full_assembly_occt.py <dir with upstream v2/freecad/*.FCStd> <out dir for parts/> \
        full_assembly_occt.json

Upstream: github.com/kachurovskiy/modulathe, commit 12fb197bc0caeaf15062fc1c5869d2be6af981cf,
MIT, Copyright (c) 2024 Maxim Kachurovskiy (see LICENSE next to this file).

Every `App::Link` of `Assembly.FCStd` is resolved to its external file and PartDesign body.
A body's shape (`<Body>.Shape.brp`, the feature Tip) is stored moved by the body's own
`Placement`; with `LinkTransform = false` the link shows the shape back in the body's own
frame, moved by the link's `Placement`. So per instance:

    part   = inverse(body Placement) * stored shape       (written once per unique part)
    FreeCAD = link Placement * part
    ISO 841 = A * FreeCAD,  A: (x, y, z) -> (x, 15 - y, -115.5 - z)   (a proper rotation)

(z = 0 at the chuck jaw front face, X radial, Z towards the tailstock). Links whose
`Visibility` is false are not instanced and are listed under `hidden`. The manifest lists per
instance the part file, the 4x4 matrix part -> ISO 841 (row-major, mm), the kinematic group
and the OCCT volume and exact-ish bounding box of the placed solid (reference values).
The upstream has no chuck; the native chuck of `intuicam-io` stands in for it.
"""
import json, math, re, sys, zipfile, os
from OCP.BRepTools import BRepTools
from OCP.BRep import BRep_Builder
from OCP.TopoDS import TopoDS_Shape
from OCP.GProp import GProp_GProps
from OCP.BRepGProp import BRepGProp
from OCP.Bnd import Bnd_Box
from OCP.BRepBndLib import BRepBndLib
from OCP.BRepBuilderAPI import BRepBuilderAPI_Transform
from OCP.TopExp import TopExp_Explorer
from OCP.TopAbs import TopAbs_SOLID
from OCP.BRepBuilderAPI import BRepBuilderAPI_NurbsConvert
from OCP.gp import gp_Trsf, gp_Quaternion, gp_Vec, gp_Mat
from OCP.STEPControl import STEPControl_Reader, STEPControl_Writer, STEPControl_AsIs
from OCP.Interface import Interface_Static

# kinematic groups by link name (decided from the placed positions and the upstream structure)
def _g(group, *labels):
    return {l: group for l in labels}


GROUPS = {
    **_g("spindle", "Spindle125_50_45", "SpindleGear60GT3", "ShaftKey4x4"),
    # Z carriage (MiddlePlate) and everything bolted to it: Z ballnut + housing, the four
    # HGH20CA blocks on the Z rails, the four HGW15CC blocks the cross slide rails run in,
    # the X ball nut housing (its 2 counterbored M5 holes on the plate's, in the plate's
    # 7 mm channel), bellows and guards
    **_g("carriage_z", "MiddlePlate", "DFU1605Nut", "DSG16H_", "HGH20CA", "HGH20CA001",
         "HGH20CA002", "HGH20CA003", "HGW15CC", "HGW15CC001", "HGW15CC002", "HGW15CC003",
         "BallNutMount2M5", "MiddlePlateBellow1", "MiddlePlateBellow002",
         "MiddlePlateBellow2", "MiddlePlateBellow3", "MiddlePlateGuard1", "MiddlePlateGuard2"),
    # cross slide (TopPlate) rides on the carriage: its rails, the X screw with its end
    # support BF10 and motor mount HM10-57 (both on the TopPlate's tapped holes at x 140 and
    # -116.5, z -22.5 / 23.5; issue #260), toolpost, tool
    **_g("cross_slide_x", "TopPlate", "RailHGR15_300", "RailHGR15_301", "SFU1204_X", "BF10",
         "HM10_57", "Toolpost60", "ToolParting20", "TopPlateGuardLong1", "TopPlateGuardLong2",
         "TopPlateGuardShort1", "TopPlateGuardShort2"),
    **_g("tailstock", "Tailstock100", "TailstockPlate", "HGH20CA004", "HGH20CA005",
         "HGH20CA006", "HGH20CA007"),
}
# links whose upstream placement is the file origin (never mounted upstream); flagged, not moved
UNPLACED = {"BallNut1204"}
# Deviation from the upstream assembly (issue #260): the toolpost (and the blade it holds) is
# bolted 40 mm further along +X, on the TopPlate's own M8 grid (holes at x 20, 40, 80 ...
# on z -49.6; the cube's holes at its x 0, 20, 40 then sit on 40 and 80 instead of 20 and
# 40). With the X screw on the cross slide the slide's stroke is 122 mm (HM10-57 meets the
# end of the MiddlePlate pocket, the short guard meets the HGW15CC blocks); at the upstream
# toolpost position the tool tip could not leave the axis by more than 37 mm, i.e. never
# clear the Ø125 chuck. Shifted, the tip reaches X -45 .. 77.
TOOLPOST_SHIFT_X = 40.0
SHIFTED = {"Toolpost60", "ToolParting20"}


# Parts that the solidcore STEP reader (the kernel) refuses as OCCT writes them; the STEP file
# is written the way it reads, the manifest keeps OCCT's volume and box of the original shape.
#  - Spindle125-50-45: spline edges on cylinders; the pcurves the kernel fits for them blow its
#    volume-sign work budget ("net past 4096 control points"). Written without pcurves
#    (write.surfacecurve.mode 0) the kernel makes its own, exactly: same geometry.
#  - Motor1100w: a hyperbola edge on a cone whose given pcurve is shorter than the edge. The
#    shape is converted to NURBS (BRepBuilderAPI_NurbsConvert, volume +0.15 %) first.
WORKAROUNDS = {
    "Spindle125-50-45": "STEP written without pcurves (kernel makes its own)",
    "Motor1100w": "STEP written as NURBS without pcurves (volume +0.15 % against the original)",
}


def prop(xml_obj, name):
    return re.search(r'<Property name="%s"[^>]*>(.*?)</Property>' % name, xml_obj, re.S).group(1)


def placement(blob):
    a = dict(re.findall(r'(\w+)="([^"]*)"', re.search(r"<PropertyPlacement ([^/]*)/>", blob).group(1)))
    f = lambda k: float(a[k])
    return (f("Px"), f("Py"), f("Pz")), (f("Q0"), f("Q1"), f("Q2"), f("Q3"))


def trsf(p, q):
    t = gp_Trsf()
    t.SetRotation(gp_Quaternion(*q))
    t.SetTranslationPart(gp_Vec(*p))
    return t


def to_iso(t):
    """FreeCAD-frame gp_Trsf -> ISO 841 4x4 (rows): A * t with A = diag(1, -1, -1) and
    translation (0, 15, -115.5)."""
    m = [[t.Value(i, j) for j in range(1, 5)] for i in range(1, 4)]
    sign, off = (1.0, -1.0, -1.0), (0.0, 15.0, -115.5)
    rows = [[sign[i] * m[i][j] + (off[i] if j == 3 else 0.0) for j in range(4)] for i in range(3)]
    return rows + [[0.0, 0.0, 0.0, 1.0]]


def objects(xml):
    od = xml.split("<ObjectData")[1]
    return {m.group(1): m.group(2) for m in re.finditer(r'<Object name="([^"]*)"[^>]*>(.*?)</Object>', od, re.S)}


def main(d, out, manifest):
    os.makedirs(out, exist_ok=True)
    asm = zipfile.ZipFile(d + "/Assembly.FCStd").read("Document.xml").decode()
    docs, names = {}, objects(asm)
    parts, insts, hidden, seen = {}, [], [], {}
    for link, blob in names.items():
        x = re.search(r'<XLink file="([^"]+)" stamp="[^"]*" name="([^"]*)"', blob)
        if not x:
            continue
        f, body = x.groups()
        vis = re.search(r'<Property name="Visibility"[^>]*>\s*<Bool value="(\w+)"', blob)
        if vis and vis.group(1) != "true":
            hidden.append({"link": link, "file": f, "body": body})
            continue
        z = docs.setdefault(f, zipfile.ZipFile("%s/%s" % (d, f)))
        bdoc = objects(z.read("Document.xml").decode())[body]
        if not re.search(r"<Extension type=\"App::LinkExtension\"", blob) or "false" not in prop(blob, "LinkTransform"):
            raise SystemExit("unsupported link transform: " + link)
        key = (f, body)
        stem = f[:-6] + ("" if body in ("Body",) else "-" + body)
        if key not in seen:
            s = TopoDS_Shape()
            tmp = "/tmp/_fa_%s.brp" % stem
            open(tmp, "wb").write(z.read("%s.Shape.brp" % body))
            BRepTools.Read_s(s, tmp, BRep_Builder())
            bp, bq = placement(prop(bdoc, "Placement"))
            s = BRepBuilderAPI_Transform(s, trsf(bp, bq).Inverted(), True).Shape()
            Interface_Static.SetCVal_s("write.step.schema", "AP242")
            Interface_Static.SetIVal_s("write.surfacecurve.mode", 0 if stem in WORKAROUNDS else 1)
            w = STEPControl_Writer()
            w.Transfer(BRepBuilderAPI_NurbsConvert(s, True).Shape() if stem == "Motor1100w" else s,
                       STEPControl_AsIs)
            assert w.Write("%s/%s.step" % (out, stem)) == 1
            if stem in WORKAROUNDS:
                # the kernel reads the file OCCT writes after reading its own export back
                # (its pcurves rebuilt from the 3D curves), not the one from the .brp directly
                rd = STEPControl_Reader()
                rd.ReadFile("%s/%s.step" % (out, stem))
                rd.TransferRoots()
                w = STEPControl_Writer()
                w.Transfer(rd.OneShape(), STEPControl_AsIs)
                assert w.Write("%s/%s.step" % (out, stem)) == 1
            seen[key] = (stem, s)
        stem, s = seen[key]
        lp, lq = placement(prop(blob, "Placement"))
        lt = trsf(lp, lq)
        iso = to_iso(lt)
        if link in SHIFTED:
            iso[0][3] += TOOLPOST_SHIFT_X
        # the instance in ISO 841: apply the 3x4 directly
        t = gp_Trsf()
        t.SetValues(*[iso[i][j] for i in range(3) for j in range(4)])
        ps = BRepBuilderAPI_Transform(s, t, True).Shape()
        g = GProp_GProps(); BRepGProp.VolumeProperties_s(ps, g)
        b = Bnd_Box(); BRepBndLib.AddOptimal_s(ps, b, False, False)
        lo, hi = b.CornerMin(), b.CornerMax()
        e = TopExp_Explorer(ps, TopAbs_SOLID); n = 0
        while e.More():
            n += 1; e.Next()
        c = g.CentreOfMass()
        insts.append({"label": link, "part": stem, "source": "%s:%s" % (f, body), "matrix": iso,
                      "group": GROUPS.get(link, "static"), "solids": n,
                      **({"workaround": WORKAROUNDS[stem]} if stem in WORKAROUNDS else {}),
                      **({"warning": "upstream link placement is the document origin (not mounted)"}
                         if link in UNPLACED else {}),
                      **({"deviation": "moved %+g mm in X on the TopPlate's bolt grid (issue #260)"
                          % TOOLPOST_SHIFT_X} if link in SHIFTED else {}), "volume": g.Mass(),
                      "centroid": [c.X(), c.Y(), c.Z()],
                      "min": [lo.X(), lo.Y(), lo.Z()], "max": [hi.X(), hi.Y(), hi.Z()]})
    open(manifest, "w").write(json.dumps({"reader": "Open CASCADE (OCP %s)" % __import__("OCP").__version__,
                      "upstream": "kachurovskiy/modulathe 12fb197bc0caeaf15062fc1c5869d2be6af981cf (MIT)",
                      "frame": "ISO 841, mm; (x,y,z)=(x,15-y,-115.5-z) of the FreeCAD assembly",
                      "hidden": hidden,
                      "instances": "@@"}, indent=1).replace('"@@"', "[\n" + ",\n".join(
                          " " + json.dumps(i) for i in insts) + "\n]"))


main(*sys.argv[1:4])
