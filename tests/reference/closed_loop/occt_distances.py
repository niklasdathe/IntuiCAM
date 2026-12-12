"""Offline Open CASCADE reference for the C3 mesh distances (closed-loop plan, C3 gate:
"Open CASCADE BRepExtrema_DistShapeShape offline on the B-rep parts at 50 sampled poses").

    python3 -I occt_distances.py <dir of ModuLathe part STEP files> \
        ../machines/modulathe_v2/full_assembly_occt.json occt_distances.json

The part files are the ones `full_assembly_occt.py` writes (not in the repository; ModuLathe
by Maxim Kachurovskiy, MIT). Each part is placed by its manifest matrix (the model pose) and
then moved with its group to the twin pose (x, z): the cross slide by (x - X0, 0, z - Z0),
the carriage by (0, 0, z - Z0), from the model pose's tool-tip reference (X0, Z0), 20 mm
outside the Toolpost60's -X face, in its chuck-side -Z face (IntuiCAM issue #234; X0 = 10,
Z0 = -79.5 since issue #260 bolted the toolpost 40 mm further out). Pairs are slide parts against
static and tailstock parts that come close inside the soft limits; poses step towards their
first contact.
"""
import json, sys, os
from OCP.STEPControl import STEPControl_Reader
from OCP.IFSelect import IFSelect_RetDone
from OCP.gp import gp_Trsf, gp_Vec
from OCP.BRepBuilderAPI import BRepBuilderAPI_Transform
from OCP.BRepExtrema import BRepExtrema_DistShapeShape

parts_dir, manifest_path, out_path = sys.argv[1:4]
manifest = {i["label"]: i for i in json.load(open(manifest_path))["instances"]}
cache = {}
_tp = manifest["Toolpost60"]
X0, Z0 = 0.5 * (_tp["min"][0] + _tp["max"][0]) - 50.0, _tp["min"][2]


def placed(label):
    if label in cache:
        return cache[label]
    inst = manifest[label]
    r = STEPControl_Reader()
    assert r.ReadFile(os.path.join(parts_dir, inst["part"] + ".step")) == IFSelect_RetDone
    r.TransferRoots()
    shape = r.OneShape()
    m = inst["matrix"]
    t = gp_Trsf()
    t.SetValues(*m[0], *m[1], *m[2])
    shape = BRepBuilderAPI_Transform(shape, t, True).Shape()
    cache[label] = (inst["group"], shape)
    return cache[label]


def moved(label, x, z):
    group, shape = placed(label)
    if group == "cross_slide_x":
        v = gp_Vec(x - X0, 0.0, z - Z0)
    elif group == "carriage_z":
        v = gp_Vec(0.0, 0.0, z - Z0)
    else:
        return shape
    t = gp_Trsf()
    t.SetTranslation(v)
    return BRepBuilderAPI_Transform(shape, t, True).Shape()


# (moving part, other part, X values, twin Z of first contact from the bounding boxes)
STEPS = [0.05, 0.3, 1.0, 3.0, 10.0]
pairs = [
    ("TopPlateGuardLong1", "TailstockPlate", [0.0, 40.0, 75.0], 344.0 - 163.0),
    ("TopPlate", "Tailstock100", [0.0, 40.0, 75.0], 344.5 - 160.0),
    ("TopPlateGuardShort2", "TailstockPlate", [70.0], 344.0 - 163.0),  # its edge at x -90 (#260)
    ("HGH20CA001", "HGH20CA004", [0.0], 342.5 - 160.0),
    ("MiddlePlateBellow3", "Head", [0.0], None),
    ("Toolpost60", "Tailstock100", [10.0], 344.5 - 60.0),
]
rows = []
for a, b, xs, z_contact in pairs:
    if z_contact is None:
        # the bellows near the headstock at the Z soft limit (twin z -80) and back from it
        poses = [(xs[0], z) for z in (-80.0, -79.5, -78.0, -75.0, -70.0)]
    else:
        poses = [(x, z_contact - s) for x in xs for s in STEPS]
    for x, z in poses:
        sa = moved(a, x, z)
        _, sb = placed(b)
        d = BRepExtrema_DistShapeShape(sa, sb)
        assert d.IsDone()
        pa, pb = d.PointOnShape1(1), d.PointOnShape2(1)
        rows.append({
            "a": f"{manifest[a]['group']}/{a}", "b": f"{manifest[b]['group']}/{b}",
            "x": x, "z": z, "distance": d.Value(),
            "point_a": [pa.X(), pa.Y(), pa.Z()], "point_b": [pb.X(), pb.Y(), pb.Z()],
        })
        print(rows[-1]["a"], rows[-1]["b"], x, z, round(d.Value(), 6))
json.dump({
    "about": "Open CASCADE (OCP) BRepExtrema_DistShapeShape between ModuLathe v2 B-rep parts at twin poses (x, z), the reference of the C3 mesh distances. Made by occt_distances.py.",
    "rows": rows,
}, open(out_path, "w"), indent=1)
print(len(rows), "rows")
