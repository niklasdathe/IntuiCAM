"""Offline Open CASCADE reference for `intui_turret_housing_into_tailstock`: the machine X where
the slides of the Intui lathe first meet its parked tailstock at machine Z 155.

    python3 -I occt_intui_tailstock.py <linuxcnc-lathe-sim>/vismach/models/intui_lathe

The STEP files stand at pose zero (`manifest.json`, "frame"); the cross slide moves by (x, 0, z),
where z is machine Z + 100 (the chuck jaws stand at machine Z -100).
The distance is Open CASCADE's exact one (`BRepExtrema_DistShapeShape`, cadquery-ocp 8.0.1.1),
bisected to 0.1 um between X -20 and X 20.
"""
import glob, os, sys
from OCP.BRepExtrema import BRepExtrema_DistShapeShape
from OCP.IFSelect import IFSelect_RetDone
from OCP.STEPControl import STEPControl_Reader
from OCP.TopLoc import TopLoc_Location
from OCP.gp import gp_Trsf, gp_Vec

Z = 155.0 + 100.0


def read(path):
    r = STEPControl_Reader()
    assert r.ReadFile(path) == IFSelect_RetDone, path
    r.TransferRoots()
    return r.OneShape()


def parts(group):
    files = sorted(glob.glob(os.path.join(sys.argv[1], group, "*.step")))
    return {f"{group}/{os.path.basename(f)[:-5]}": read(f) for f in files}


def distance(a, b, x):
    t = gp_Trsf()
    t.SetTranslation(gp_Vec(x, 0.0, Z))
    e = BRepExtrema_DistShapeShape(a.Moved(TopLoc_Location(t)), b)
    assert e.Perform() or e.IsDone()
    return e.Value()


for a, slide in parts("cross_slide_x").items():
    for b, still in parts("tailstock").items():
        lo, hi = -20.0, 20.0
        if distance(slide, still, lo) > 0.0:
            continue
        while hi - lo > 1e-4:
            mid = 0.5 * (lo + hi)
            if distance(slide, still, mid) > 0.0:
                hi = mid
            else:
                lo = mid
        print(f"{a} meets {b} at X {hi:.3f}", flush=True)
