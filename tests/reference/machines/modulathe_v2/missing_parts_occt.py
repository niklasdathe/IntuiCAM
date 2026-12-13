"""Offline (Open CASCADE via OCP): the ModuLathe v2 parts that the upstream `Assembly.FCStd`
does not link, added to the full-assembly manifest.

    python -I missing_parts_occt.py <dir with upstream v2/freecad/*.FCStd> <parts dir> \
        full_assembly_occt.json

Run after `full_assembly_occt.py`. Idempotent: instances it added before (they carry an
`origin`) are dropped and made again. Each added instance records in `origin`:

- `kind`: `upstream-body` (a body of an upstream part file that the assembly does not link,
  placed by the sibling rule below), `upstream-part` (an upstream part the assembly already
  uses, placed once more where the upstream documents it), or `generated` (built here from a
  standard or closed form; nothing upstream models it);
- `source` and `license`;
- `placement`: how the placement was decided, and how sure it is.

Sibling rule: the bodies of one FreeCAD file share the file's frame. A link of the assembly
places body B of file F by `link Placement * inverse(B Placement)` (see
`full_assembly_occt.py`), so another body S of F stands at `link Placement * inverse(B
Placement) * S Placement`. Checked on the two spindle bearings that `Head.FCStd` also holds
(`Body018`, `Body019`): placed by the rule they land on the assembly's own bearing links to
0.01 mm.

Generated parts are single solids of planes, cylinders and cones, in a part frame of their
own; dimensions are cited where a standard or published data gives them and marked
**estimated** where nothing does (the vendor drawings of the AliExpress tailstock were not
reachable).
"""
import json, math, os, re, sys, zipfile

from OCP.BRep import BRep_Builder
from OCP.BRepAlgoAPI import BRepAlgoAPI_Cut, BRepAlgoAPI_Fuse
from OCP.BRepBndLib import BRepBndLib
from OCP.BRepBuilderAPI import (BRepBuilderAPI_MakePolygon, BRepBuilderAPI_MakeFace,
                                BRepBuilderAPI_Transform)
from OCP.BRepGProp import BRepGProp
from OCP.BRepPrimAPI import (BRepPrimAPI_MakeBox, BRepPrimAPI_MakeCone,
                             BRepPrimAPI_MakeCylinder, BRepPrimAPI_MakePrism)
from OCP.BRepTools import BRepTools
from OCP.Bnd import Bnd_Box
from OCP.GProp import GProp_GProps
from OCP.Interface import Interface_Static
from OCP.STEPControl import STEPControl_AsIs, STEPControl_Writer
from OCP.ShapeUpgrade import ShapeUpgrade_UnifySameDomain
from OCP.TopAbs import TopAbs_SOLID
from OCP.TopExp import TopExp_Explorer
from OCP.TopoDS import TopoDS_Shape
from OCP.gp import gp_Ax2, gp_Dir, gp_Pnt, gp_Quaternion, gp_Trsf, gp_Vec

MIT = "MIT, Copyright (c) 2024 Maxim Kachurovskiy (github.com/kachurovskiy/modulathe 12fb197)"
OWN = "MIT OR Apache-2.0 (IntuiCAM; geometry built from the cited dimensions)"


# --- FreeCAD files ------------------------------------------------------------------------

def prop(xml_obj, name):
    return re.search(r'<Property name="%s"[^>]*>(.*?)</Property>' % name, xml_obj, re.S).group(1)


def objects(xml):
    od = xml.split("<ObjectData")[1]
    return {m.group(1): m.group(2)
            for m in re.finditer(r'<Object name="([^"]*)"[^>]*>(.*?)</Object>', od, re.S)}


def placement(blob):
    a = dict(re.findall(r'(\w+)="([^"]*)"', re.search(r"<PropertyPlacement ([^/]*)/>", blob).group(1)))
    f = lambda k: float(a[k])
    t = gp_Trsf()
    t.SetRotation(gp_Quaternion(f("Q0"), f("Q1"), f("Q2"), f("Q3")))
    t.SetTranslationPart(gp_Vec(f("Px"), f("Py"), f("Pz")))
    return t


def to_iso(t):
    """FreeCAD-frame gp_Trsf -> ISO 841 rows (as `full_assembly_occt.py`)."""
    m = [[t.Value(i, j) for j in range(1, 5)] for i in range(1, 4)]
    sign, off = (1.0, -1.0, -1.0), (0.0, 15.0, -115.5)
    return [[sign[i] * m[i][j] + (off[i] if j == 3 else 0.0) for j in range(4)]
            for i in range(3)] + [[0.0, 0.0, 0.0, 1.0]]


class Upstream:
    def __init__(self, d):
        self.d, self.zips = d, {}
        self.asm = objects(zipfile.ZipFile(d + "/Assembly.FCStd").read("Document.xml").decode())

    def zip(self, f):
        return self.zips.setdefault(f, zipfile.ZipFile("%s/%s" % (self.d, f)))

    def body_pl(self, f, b):
        return placement(prop(objects(self.zip(f).read("Document.xml").decode())[b], "Placement"))

    def part(self, f, b):
        """The body's shape in its own frame (inverse of its Placement applied)."""
        s = TopoDS_Shape()
        tmp = "/tmp/_mp_%s_%s.brp" % (f, b)
        open(tmp, "wb").write(self.zip(f).read("%s.Shape.brp" % b))
        BRepTools.Read_s(s, tmp, BRep_Builder())
        return BRepBuilderAPI_Transform(s, self.body_pl(f, b).Inverted(), True).Shape()

    def sibling(self, f, b, link, anchor):
        """ISO matrix of body `b` of file `f` by the link that places body `anchor` of `f`."""
        lp = placement(prop(self.asm[link], "Placement"))
        t = lp.Multiplied(self.body_pl(f, anchor).Inverted()).Multiplied(self.body_pl(f, b))
        return to_iso(t)


# --- matrices -------------------------------------------------------------------------------

def mat(rot, t):
    return [list(rot[i]) + [t[i]] for i in range(3)] + [[0.0, 0.0, 0.0, 1.0]]


def mul(a, b):
    return [[sum(a[i][k] * b[k][j] for k in range(4)) for j in range(4)] for i in range(4)]


I3 = ((1, 0, 0), (0, 1, 0), (0, 0, 1))


def trsf_of(m):
    t = gp_Trsf()
    t.SetValues(*[float(m[i][j]) for i in range(3) for j in range(4)])
    return t


# --- solids ---------------------------------------------------------------------------------

def cyl(r, h, p=(0, 0, 0), d=(0, 0, 1)):
    return BRepPrimAPI_MakeCylinder(gp_Ax2(gp_Pnt(*p), gp_Dir(*d)), r, h).Shape()


def cone(r1, r2, h, p=(0, 0, 0), d=(0, 0, 1)):
    return BRepPrimAPI_MakeCone(gp_Ax2(gp_Pnt(*p), gp_Dir(*d)), r1, r2, h).Shape()


def box(lo, hi):
    return BRepPrimAPI_MakeBox(gp_Pnt(*lo), gp_Pnt(*hi)).Shape()


def fuse(*s):
    out = s[0]
    for x in s[1:]:
        out = BRepAlgoAPI_Fuse(out, x).Shape()
    return clean(out)


def cut(a, *b):
    for x in b:
        a = BRepAlgoAPI_Cut(a, x).Shape()
    return clean(a)


def clean(s):
    u = ShapeUpgrade_UnifySameDomain(s, True, True, False)
    u.Build()
    return u.Shape()


def solids(s):
    e, n = TopExp_Explorer(s, TopAbs_SOLID), 0
    while e.More():
        n += 1
        e.Next()
    return n


def belt_hull(c1, r1, c2, r2, z0, w):
    """Prism (height w from z0) over the convex hull of two discs: discs + the quadrilateral
    of the outer tangent points (closed form: the tangent from the centre line at
    angle ±(pi/2 + asin((r1 - r2)/C)))."""
    dx, dy = c2[0] - c1[0], c2[1] - c1[1]
    C = math.hypot(dx, dy)
    base = math.atan2(dy, dx)
    a = math.pi / 2 - math.asin((r1 - r2) / C)
    pts = []
    for sgn in (1, -1):
        ang = base + sgn * a
        pts.append((c1[0] + r1 * math.cos(ang), c1[1] + r1 * math.sin(ang)))
        pts.append((c2[0] + r2 * math.cos(ang), c2[1] + r2 * math.sin(ang)))
    quad = [pts[0], pts[1], pts[3], pts[2]]
    poly = BRepBuilderAPI_MakePolygon()
    for x, y in quad:
        poly.Add(gp_Pnt(x, y, z0))
    poly.Close()
    face = BRepBuilderAPI_MakeFace(poly.Wire()).Face()
    prism = BRepPrimAPI_MakePrism(face, gp_Vec(0, 0, w)).Shape()
    return fuse(prism, cyl(r1, w, (c1[0], c1[1], z0)), cyl(r2, w, (c2[0], c2[1], z0)))


# --- generated parts ------------------------------------------------------------------------

# ISO 296:1991 / DIN 228-1, Morse taper No. 2: gauge diameter D = 17.780 mm, taper 1:20.020.
# The taper length (75 mm) and the live-centre body are estimated (vendor data not reachable).
MT2_D, MT2_TAPER, MT2_L = 17.780, 1 / 20.020, 75.0


def live_centre_mt2():
    """Revolving centre, axis +z from the point (z = 0): 60° point (ISO 298 centre angle),
    nose Ø20, bearing body Ø40 × 30, MT2 shank from the body's back face (gauge plane)."""
    tip_h = 10.0 / math.tan(math.radians(30.0))
    point = cone(0.0, 10.0, tip_h)
    nose = cyl(10.0, 10.0, (0, 0, tip_h))
    body = cyl(20.0, 30.0, (0, 0, tip_h + 10.0))
    g = tip_h + 40.0
    shank = cone(MT2_D / 2, MT2_D / 2 - MT2_L * MT2_TAPER / 2, MT2_L, (0, 0, g))
    return fuse(point, nose, body, shank), g


def tailstock_quill(gauge_from_front):
    """Quill Ø27 (fits the Ø27.12 bore of the upstream Tailstock100) × 120, with the MT2
    socket from its front face; frame: axis +z, front face at z = 0. Estimated."""
    q = cyl(13.5, 120.0)
    sock = cone(MT2_D / 2 + 0.001, MT2_D / 2 - MT2_L * MT2_TAPER / 2, MT2_L + 0.002, (0, 0, -0.001))
    return cut(q, sock)


def tailstock_handwheel():
    """Screw housing Ø36 × 25, hub Ø24 × 15, wheel Ø80 × 10 and handle Ø12 × 30 at r 32;
    frame: axis +z from the tailstock's back face (z = 0). Estimated."""
    return fuse(cyl(18.0, 25.0), cyl(12.0, 15.0, (0, 0, 25.0)), cyl(40.0, 10.0, (0, 0, 30.0)),
                cyl(6.0, 30.0, (32.0, 0, 40.0)))


def threaded_rod_m12(length):
    """M12 threaded rod (DIN 976-1), shown at the nominal Ø12 (ISO 261), thread not
    modelled; axis +y from y = 0."""
    return cyl(6.0, length, (0, 0, 0), (0, 1, 0))


# Gates PowerGrip GT3, 3 mm pitch: pitch line differential 0.381 mm, belt thickness 2.41 mm,
# tooth height 1.14 mm (Gates PowerGrip GT3 belt drives design manual, belt section table).
GT3_PITCH, GT3_PLD, GT3_T, GT3_TOOTH = 3.0, 0.381, 2.41, 1.14


def spindle_belt(c_spindle, z_spindle, c_motor, w):
    """The motor belt as a toothless band (the land between the pulleys' outside diameters
    and the belt back), in the machine frame directly (identity matrix)."""
    rs = 60 * GT3_PITCH / (2 * math.pi) - GT3_PLD
    rm = 30 * GT3_PITCH / (2 * math.pi) - GT3_PLD
    t = GT3_T - GT3_TOOTH
    outer = belt_hull(c_spindle, rs + t, c_motor, rm + t, z_spindle, w)
    inner = belt_hull(c_spindle, rs, c_motor, rm, z_spindle - 1.0, w + 2.0)
    return cut(outer, inner)


def pitch_length(C, n1, n2):
    """Closed form belt pitch length for two pulleys (pitch diameters D, d; centres C)."""
    D, d = n1 * GT3_PITCH / math.pi, n2 * GT3_PITCH / math.pi
    phi = math.asin((D - d) / (2 * C))
    return 2 * C * math.cos(phi) + math.pi * (D + d) / 2 + phi * (D - d)


# ISO 1832 DCMT 11T304: 55° rhombus (D), inscribed circle 9.525, thickness 3.97 (T3), corner
# radius 0.4 (04). ISO 5608 SDJCR 2020K11: h = b = 20, l1 = 125 (K), kappa_r 93°; f = 25 and
# the head length 4/3·b are IntuiCAM's `HolderBody::from_code` values (**unverified**).
D_IC, D_S, D_RE, D_EPS = 9.525, 3.97, 0.4, 55.0


def turning_tool_sdjcr2020():
    """Holder SDJCR 2020K11 with its DCMT insert in the lathe's own orientation: frame with
    the cutting corner (sharp point of the insert's nose) at the origin, shank along +x, the
    cutting-edge plane y = 0 (ISO 5608 §3.6.1, h1 = h: the shank top face), the shank below
    it (+y, the ISO 841 Y of the model points to the bed), the shank across z from
    f - b = 5 to f = 25 (the back face away from the chuck), the major edge 93° to the feed
    direction -z. Insert: rhombus at the corner, bisector of the 55° corner between the
    edges; nose radius by a fillet."""
    from OCP.BRepFilletAPI import BRepFilletAPI_MakeFillet
    from OCP.TopAbs import TopAbs_EDGE
    from OCP.TopoDS import TopoDS
    from OCP.BRepAdaptor import BRepAdaptor_Curve
    h, b, f, l1 = 20.0, 20.0, 25.0, 125.0
    # edges in the (x, z) plane: the major edge leaves the corner at kappa_r = 93° from the
    # feed direction (-z), towards +x; the minor edge at 93 + 55 = 148°
    kr, eps = math.radians(93.0), math.radians(D_EPS)
    e1 = (math.sin(kr), -math.cos(kr))  # (x, z): the feed direction -z turned by kappa_r to +x
    a1 = math.atan2(e1[1], e1[0])
    a2 = a1 + eps
    # rhombus side from the inscribed circle: d = side * sin(eps)
    side = D_IC / math.sin(eps)
    p0 = (0.0, 0.0)
    p1 = (side * math.cos(a1), side * math.sin(a1))
    p3 = (side * math.cos(a2), side * math.sin(a2))
    p2 = (p1[0] + p3[0], p1[1] + p3[1])
    poly = BRepBuilderAPI_MakePolygon()
    for x, z in (p0, p1, p2, p3):
        poly.Add(gp_Pnt(x, 0.0, z))
    poly.Close()
    face = BRepBuilderAPI_MakeFace(poly.Wire()).Face()
    ins = BRepPrimAPI_MakePrism(face, gp_Vec(0, D_S, 0)).Shape()
    fil = BRepFilletAPI_MakeFillet(ins)
    e = TopExp_Explorer(ins, TopAbs_EDGE)
    while e.More():
        ed = TopoDS.Edge(e.Current())
        c = BRepAdaptor_Curve(ed)
        a, bpt = c.Value(c.FirstParameter()), c.Value(c.LastParameter())
        if abs(a.X() - bpt.X()) < 1e-9 and abs(a.Z() - bpt.Z()) < 1e-9 and abs(a.X()) < 1e-6 and abs(a.Z()) < 1e-6:
            fil.Add(D_RE, ed)
        e.Next()
    ins = fil.Shape()
    # head: from behind the insert to the plain shank, cut back behind the insert's edges
    l2 = 4.0 / 3.0 * b
    shank = box((l2, 0.0, f - b), (l1, h, f))
    head = box((side * 0.35, D_S, f - b), (l2 + 0.001, h, f))
    seat = box((1.0, D_S, 1.0), (l2, h, f - b + 0.001))
    return fuse(ins, shank, head, seat)


# --- main -----------------------------------------------------------------------------------

def write_step(shape, path):
    Interface_Static.SetCVal_s("write.step.schema", "AP242")
    Interface_Static.SetIVal_s("write.surfacecurve.mode", 1)
    w = STEPControl_Writer()
    w.Transfer(shape, STEPControl_AsIs)
    assert w.Write(path) == 1, path


def record(label, stem, shape, matrix, group, origin, source):
    ps = BRepBuilderAPI_Transform(shape, trsf_of(matrix), True).Shape()
    g = GProp_GProps()
    BRepGProp.VolumeProperties_s(ps, g)
    b = Bnd_Box()
    BRepBndLib.AddOptimal_s(ps, b, False, False)
    lo, hi, c = b.CornerMin(), b.CornerMax(), g.CentreOfMass()
    n = solids(shape)
    assert n == 1, (label, n)
    return {"label": label, "part": stem, "source": source, "matrix": matrix, "group": group,
            "solids": n, "volume": g.Mass(), "centroid": [c.X(), c.Y(), c.Z()],
            "min": [lo.X(), lo.Y(), lo.Z()], "max": [hi.X(), hi.Y(), hi.Z()], "origin": origin}


def main(d, out, manifest_path):
    up = Upstream(d)
    doc = json.load(open(manifest_path))
    insts = [i for i in doc["instances"] if "origin" not in i]
    by = {i["label"]: i for i in insts}
    added, shapes = [], {}

    def part_from_upstream(f, b, stem):
        if stem not in shapes:
            shapes[stem] = up.part(f, b)
            if not os.path.exists("%s/%s.step" % (out, stem)):  # parts of the assembly stay
                write_step(shapes[stem], "%s/%s.step" % (out, stem))
        return shapes[stem]

    def generated(stem, shape):
        shapes[stem] = shape
        write_step(shape, "%s/%s.step" % (out, stem))
        return shape

    # 1. bodies of upstream files that the assembly does not link (sibling rule)
    siblings = [
        # label, file, body, anchor link, anchor body, group, what
        ("Display_NX8048P050", "H5Mount.FCStd", "Body007", "h5case", "Body004", "static",
         "5\" Nextion display NX8048P050-011C in the controller case"),
        ("ESP32_WROOM_1", "H5Mount.FCStd", "Body", "h5case", "Body004", "static",
         "ESP32-WROOM-1 module of the controller"),
        ("HandwheelEncoder1", "Handwheels.FCStd", "Body", "Base", "Body055", "static",
         "encoder behind the first handwheel"),
        ("HandwheelEncoder2", "Handwheels.FCStd", "Body053", "Base", "Body055", "static",
         "encoder behind the second handwheel"),
        ("PowerSupply48V", "Cabinet.FCStd", "Body", "Cabinet", "Body002", "static",
         "48 V power supply (upstream body 'Block48')"),
        ("PowerSupply5V", "Cabinet.FCStd", "Body001", "Cabinet", "Body002", "static",
         "5 V power supply (upstream body 'Block5')"),
        ("CabinetLid", "Cabinet.FCStd", "Body003", "Cabinet", "Body002", "static",
         "cabinet lid (also upstream step/CabinetLid.step)"),
        ("SpindleStopHolder", "Head.FCStd", "Body015", "Head", "Body", "static",
         "holder of the 9 mm spindle-lock rod (upstream README 'Spindle stop')"),
    ]
    for label, f, b, link, anchor, group, what in siblings:
        stem = f[:-6] + "-" + b
        s = part_from_upstream(f, b, stem)
        m = up.sibling(f, b, link, anchor)
        added.append(record(label, stem, s, m, group, {
            "kind": "upstream-body", "what": what, "source": "%s:%s" % (f, b), "license": MIT,
            "placement": "sibling of link %s (%s:%s), exact" % (link, f, anchor)}, "%s:%s" % (f, b)))

    # 2. the X ball nut: upstream models it (BallNut1204) but leaves the link at the origin.
    # Its flange (part z 0..8, holes on r 16) goes on the +X face of BallNutMount2M5 (x = 22,
    # tapped holes on r 16 about the screw axis y 114, z 0.5), the body (z 8..35, Ø22) into
    # the mount's Ø22 bore; the flats (part y ±15) span the mount's height (y 99..129).
    nut = by["BallNut1204"]
    s = part_from_upstream("BallNut1204.FCStd", "Body", "BallNut1204")
    keep = {k: nut[k] for k in ("label", "part", "source")}
    nut.clear()
    nut.update(record(keep["label"], keep["part"], s, mat(((0, 0, -1), (0, -1, 0), (-1, 0, 0)),
                                                          (30.0, 114.0, 0.5)), "carriage_z",
                      None, keep["source"]))
    del nut["origin"]
    nut["placement"] = ("placed in BallNutMount2M5 on the SFU1204 axis (flange holes r 16 on "
                        "the mount's tapped holes r 16; upstream link left at the origin)")

    # 3. the X stepper: the same NEMA23-100 as Z, on the HM10-57 mount (its Ø38.1 pilot bore
    # and 47.14 square of M5 holes at x = -190.6 on the screw axis y 114, z 0.5). The Z motor
    # (flange face z = -123.5, axis x 0, y 160, shaft towards +z) is turned +90° about Y
    # (z -> x) and moved so its flange sits on that face.
    zmot = by["NEMA23_100mm"]
    to_origin = mat(I3, (0.0, -160.0, 123.5))
    rot = mat(((0, 0, 1), (0, 1, 0), (-1, 0, 0)), (0.0, 0.0, 0.0))
    to_x = mat(I3, (-190.6, 114.0, 0.5))
    mx = mul(to_x, mul(rot, mul(to_origin, zmot["matrix"])))
    s = part_from_upstream("NEMA23-100.FCStd", "Body018", "NEMA23-100-Body018")
    added.append(record("NEMA23_X", "NEMA23-100-Body018", s, mx, "cross_slide_x", {
        "kind": "upstream-part", "what": "X-axis stepper on HM10-57 (README: 'NEMA23 motors')",
        "source": "NEMA23-100.FCStd:Body018", "license": MIT,
        "placement": "flange on HM10-57's motor face, pilot in its Ø38.1 bore, exact; the 100 mm "
                     "length is the Z motor's, the README does not give the X motor's"},
        "NEMA23-100.FCStd:Body018"))

    # 4. head-to-bed fastening: README 'use 4 M12 threaded rods with washers and nuts to
    # attach the head'. Head and bed have Ø12/Ø13 through holes at x ±55, z -140.5 / -245.5
    # (head top y -65, bed bottom y 250). Upstream places one nut and washer on top.
    holes = [(55.0, -140.5), (-55.0, -140.5), (55.0, -245.5), (-55.0, -245.5)]
    w0, n0 = by["M12Washer"], by["M12Nut"]
    ax = (55.0, -140.0)  # the upstream pair's axis (washer centroid x, z)
    wsh = part_from_upstream("M12Washer.FCStd", "Body", "M12Washer")
    nsh = part_from_upstream("M12Nut.FCStd", "Body", "M12Nut")
    flip = mat(((1, 0, 0), (0, -1, 0), (0, 0, -1)), (0.0, 0.0, 0.0))  # 180° about X
    for k, (hx, hz) in enumerate(holes):
        shift = mat(I3, (hx - ax[0], 0.0, hz - ax[1]))
        for which, base, shp in (("Washer", w0, wsh), ("Nut", n0, nsh)):
            src = "M12%s.FCStd:Body" % which
            if k > 0:
                added.append(record("M12%s_top%d" % (which, k + 1), "M12" + which, shp,
                                    mul(shift, base["matrix"]), "static", {
                    "kind": "upstream-part", "what": "M12 %s on the head, rod %d" % (which.lower(), k + 1),
                    "source": src, "license": MIT,
                    "placement": "as the upstream pair, moved to the head hole at x %g, z %g" % (hx, hz)},
                    src))
            # below the bed: the pair turned 180° about X ((x, y, z) -> (x, -y, -z)), the
            # washer seat (-64.75 on the head top -65 upstream) moved to the bed bottom y 250
            m = mul(mat(I3, (hx - ax[0], 250.0 - 64.75, hz + ax[1])), mul(flip, base["matrix"]))
            added.append(record("M12%s_bottom%d" % (which, k + 1), "M12" + which, shp, m, "static", {
                "kind": "upstream-part", "what": "M12 %s under the bed, rod %d" % (which.lower(), k + 1),
                "source": src, "license": MIT,
                "placement": "the upstream pair turned 180° about X onto the bed bottom (y 250); "
                             "inferred from the README, upstream shows the top pair only"}, src))
    # rods: from 1.5 above the top nut to 1.5 below the bottom nut
    y0 = n0["min"][1] - 1.5
    y1 = -n0["min"][1] + (250.0 - 64.75) + 1.5
    rod = generated("M12ThreadedRod", threaded_rod_m12(y1 - y0))
    for k, (hx, hz) in enumerate(holes):
        added.append(record("M12Rod%d" % (k + 1), "M12ThreadedRod", rod,
                            mat(I3, (hx, y0, hz)), "static", {
            "kind": "generated", "what": "M12 threaded rod %d, head to bed" % (k + 1),
            "source": "DIN 976-1 / ISO 261 M12, nominal Ø12, thread not modelled",
            "license": OWN,
            "placement": "in the head/bed hole, 1.5 mm past both nuts; length %.1f inferred" % (y1 - y0)},
            "generated:M12ThreadedRod"))

    # 5. spindle drive belt, motor pulley 30GT3 to spindle gear 60GT3 (upstream models the
    # encoder belt only). Pulley teeth between its flanges, z -291.5 .. -281.5: a 9 mm belt.
    cs, cm = (0.0, -0.5), (-143.9, 21.7)
    C = math.hypot(cm[0] - cs[0], cm[1] - cs[1])
    belt = generated("SpindleBeltGT3", spindle_belt(cs, -291.0, cm, 9.0))
    added.append(record("SpindleBeltGT3_9", "SpindleBeltGT3", belt,
                        mat(I3, (0.0, 0.0, 0.0)), "static", {
        "kind": "generated", "what": "spindle drive belt GT3, 9 mm, toothless band",
        "source": "Gates PowerGrip GT3 section (PLD 0.381, thickness 2.41, tooth 1.14); "
                  "pitch length %.1f mm by closed form for C %.2f" % (pitch_length(C, 60, 30), C),
        "license": OWN,
        "placement": "on the upstream pulley and gear centres, between the pulley flanges"},
        "generated:SpindleBeltGT3"))

    # 6. tailstock: quill, MT2 live centre, handwheel. Tailstock100's bore
    # (Ø27.12) runs along the spindle axis from its front face z 344.5 to its back 464.5.
    front, back = 344.5, 464.5
    lc, gauge = live_centre_mt2()
    q_out = 10.0
    qs = generated("TailstockQuill", tailstock_quill(0.0))
    added.append(record("TailstockQuill", "TailstockQuill", qs,
                        mat(I3, (0.0, 0.0, front - q_out)), "tailstock", {
        "kind": "generated", "what": "tailstock quill with MT2 socket",
        "source": "Ø27 from the upstream Tailstock100 bore; ISO 296 MT2 socket; length estimated",
        "license": OWN, "placement": "in the bore, %g mm out of the front face (estimated)" % q_out},
        "generated:TailstockQuill"))
    lcs = generated("LiveCentreMT2", lc)
    added.append(record("LiveCentreMT2", "LiveCentreMT2", lcs,
                        mat(I3, (0.0, 0.0, front - q_out - gauge)), "tailstock", {
        "kind": "generated", "what": "revolving centre MT2, 60° point",
        "source": "ISO 296 / DIN 228-1 MT2 (D 17.780, 1:20.020), ISO 298 60° point; body estimated",
        "license": OWN, "placement": "gauge plane at the quill's front face, on the spindle axis"},
        "generated:LiveCentreMT2"))
    hw = generated("TailstockHandwheel", tailstock_handwheel())
    added.append(record("TailstockHandwheel", "TailstockHandwheel", hw,
                        mat(I3, (0.0, 0.0, back)), "tailstock", {
        "kind": "generated", "what": "tailstock screw housing and handwheel",
        "source": "estimated (vendor drawing of the 'MT2 tailstock 100mm, Type B' not reachable)",
        "license": OWN, "placement": "on the spindle axis at the back face"},
        "generated:TailstockHandwheel"))
    # 7. a turning tool beside the upstream parting blade: Toolpost60's top face (y 20) puts
    # a 20 mm shank's cutting-edge plane on the spindle axis (h1 = h, ISO 5608 §3.6.1). The
    # blade takes the chuck-side 20 mm of the cube (z -79.5 .. -59.5); the holder's shank
    # takes the tailstock-side 20 mm (z -39.5 .. -19.5), its corner 5 mm beyond (z -44.5),
    # 30 mm out of the cube's -X face (x -10 upstream, x 30 with the toolpost moved 40 mm;
    # full_assembly_occt.TOOLPOST_SHIFT_X, issue #260).
    tt = generated("TurningToolSDJCR2020K11", turning_tool_sdjcr2020())
    face = round(by["Toolpost60"]["min"][0], 3)  # -X face, OCCT box noise ~2e-6
    added.append(record("TurningToolSDJCR2020K11", "TurningToolSDJCR2020K11", tt,
                        mat(I3, (face - 30.0, 0.0, -44.5)), "cross_slide_x", {
        "kind": "generated", "what": "turning tool SDJCR 2020K11 with insert DCMT 11T304",
        "source": "ISO 5608 (h, b, l1, kappa_r 93°), ISO 1832 (D 55°, IC 9.525, s 3.97, "
                  "r 0.4); f 25 and head length unverified (IntuiCAM HolderBody::from_code)",
        "license": OWN,
        "placement": "on Toolpost60's top beside ToolParting20; overhang 30 mm chosen"},
        "generated:TurningToolSDJCR2020K11"))

    # The README's two T-track clamp handles are not placed: the plate's only free Ø8 holes
    # over the T-tracks (x ±40.5, z 404.5) lie under Tailstock100's base, so where the
    # handles go is not determinable from the upstream model.

    doc["instances"] = insts + added
    doc["added_by"] = "missing_parts_occt.py (instances with an 'origin')"
    open(manifest_path, "w").write(json.dumps({k: v for k, v in doc.items() if k != "instances"},
                                              indent=1)[:-2] + ',\n "instances": [\n' + ",\n".join(
        " " + json.dumps(i) for i in doc["instances"]) + "\n]\n}\n")
    print("added", len(added), "instances;", len(doc["instances"]), "in all")


if __name__ == "__main__":
    main(*sys.argv[1:4])
