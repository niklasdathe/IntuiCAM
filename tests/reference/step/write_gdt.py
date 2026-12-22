# Writes an AP242 copy of the collar shaft with geometrical tolerances and datum A on its
# faces, using Open CASCADE's XDE GD&T writer.
# Usage: write_gdt.py assets/models/collar_shaft.step out.step
import sys
from OCP.STEPCAFControl import STEPCAFControl_Reader, STEPCAFControl_Writer
from OCP.STEPControl import STEPControl_AsIs
from OCP.TDocStd import TDocStd_Document
from OCP.TCollection import TCollection_ExtendedString, TCollection_HAsciiString
from OCP.XCAFDoc import XCAFDoc_DocumentTool, XCAFDoc_GeomTolerance, XCAFDoc_Datum
from OCP.XCAFDimTolObjects import (XCAFDimTolObjects_GeomToleranceObject,
    XCAFDimTolObjects_DatumObject)
import OCP.XCAFDimTolObjects as X
from OCP.collections import Sequence_TDF_Label
from OCP.TopExp import TopExp_Explorer
from OCP.TopAbs import TopAbs_FACE
from OCP.TopoDS import TopoDS
from OCP.Interface import Interface_Static
from OCP.IFSelect import IFSelect_RetDone

src, dst = sys.argv[1:3]
doc = TDocStd_Document(TCollection_ExtendedString("XmlOcaf"))
r = STEPCAFControl_Reader()
assert r.ReadFile(src) == IFSelect_RetDone and r.Transfer(doc)
st = XCAFDoc_DocumentTool.ShapeTool_s(doc.Main())
dt = XCAFDoc_DocumentTool.DimTolTool_s(doc.Main())
free = Sequence_TDF_Label()
st.GetFreeShapes(free)
part = free.Value(1)


def face_through(x, z):
    """The face the point (x, 0, z) lies in the middle of."""
    from OCP.BRepExtrema import BRepExtrema_DistShapeShape
    from OCP.BRepBuilderAPI import BRepBuilderAPI_MakeVertex
    from OCP.gp import gp_Pnt
    v = BRepBuilderAPI_MakeVertex(gp_Pnt(x, 0, z)).Vertex()
    ex = TopExp_Explorer(st.GetShape_s(part), TopAbs_FACE)
    while ex.More():
        f = TopoDS.Face(ex.Current())
        if BRepExtrema_DistShapeShape(v, f).Value() < 1e-6:
            return st.AddSubShape(part, f)
        ex.Next()
    raise SystemExit(f"no face at {x}, {z}")


FRONT, BACK, COLLAR = (10, -10), (10, -27), (15, -45)
SHOULDER, BORE = (12.5, -30), (6, -5)

dl = dt.AddDatum()
datum = XCAFDoc_Datum.Set_s(dl)
o = XCAFDimTolObjects_DatumObject()
o.SetName(TCollection_HAsciiString("A"))
o.SetPosition(1)
datum.SetObject(o)
labels = Sequence_TDF_Label()
labels.Append(face_through(*COLLAR))
dt.SetDatum(labels, dl)

for kind, value, face, to_a, diametral in [
    ("Cylindricity", 0.01, COLLAR, False, False),
    ("CircularRunout", 0.02, FRONT, True, False),
    ("Coaxiality", 0.008, FRONT, True, True),
    ("CircularityOrRoundness", 0.008, FRONT, False, False),
    ("TotalRunout", 0.01, BACK, True, False),
    ("Perpendicularity", 0.02, SHOULDER, True, False),
    ("Coaxiality", 0.02, BORE, True, True),
]:
    tl = dt.AddGeomTolerance()
    dt.SetGeomTolerance(face_through(*face), tl)
    g = XCAFDimTolObjects_GeomToleranceObject()
    g.SetType(getattr(X, "XCAFDimTolObjects_GeomToleranceType_" + kind))
    g.SetValue(value)
    if diametral:
        g.SetTypeOfValue(X.XCAFDimTolObjects_GeomToleranceTypeValue_Diameter)
    XCAFDoc_GeomTolerance.Set_s(tl).SetObject(g)
    if to_a:
        dt.SetDatumToGeomTol(dl, tl)

Interface_Static.SetIVal_s("write.step.schema", 5)  # AP242
w = STEPCAFControl_Writer()
w.SetDimTolMode(True)
assert w.Transfer(doc, STEPControl_AsIs)
assert w.Write(dst) == IFSelect_RetDone
# Open CASCADE writes the tolerances' millimetre values with the unit metre (and reads its
# own file back 1000 times too large): give them the unit they are in.
text = open(dst).read()
wrong = "( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.) )"
assert text.count(wrong) >= 7
open(dst, "w").write(text.replace(wrong, wrong.replace("$", ".MILLI.")))
print("wrote", dst)
