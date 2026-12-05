# Writes an AP242 copy of a STEP part with ISO 286 classes on its cylinders, using Open
# CASCADE's XDE GD&T writer. Usage: write_fits.py in.step out.step DIAM:CLASS...
# e.g. 20:h6 12:H7 (upper-case letter = hole).
import sys
from OCP.STEPCAFControl import STEPCAFControl_Reader, STEPCAFControl_Writer
from OCP.STEPControl import STEPControl_AsIs
from OCP.TDocStd import TDocStd_Document
from OCP.TCollection import TCollection_ExtendedString
from OCP.XCAFDoc import XCAFDoc_DocumentTool, XCAFDoc_Dimension
from OCP.XCAFDimTolObjects import (XCAFDimTolObjects_DimensionObject,
    XCAFDimTolObjects_DimensionType_Size_Diameter)
import OCP.XCAFDimTolObjects as X
from OCP.collections import Sequence_TDF_Label
from OCP.TopExp import TopExp_Explorer
from OCP.TopAbs import TopAbs_FACE
from OCP.TopoDS import TopoDS
from OCP.BRepAdaptor import BRepAdaptor_Surface
from OCP.GeomAbs import GeomAbs_Cylinder
from OCP.Interface import Interface_Static
from OCP.IFSelect import IFSelect_RetDone

src, dst, specs = sys.argv[1], sys.argv[2], sys.argv[3:]
doc = TDocStd_Document(TCollection_ExtendedString("XmlOcaf"))
r = STEPCAFControl_Reader()
assert r.ReadFile(src) == IFSelect_RetDone and r.Transfer(doc)
st = XCAFDoc_DocumentTool.ShapeTool_s(doc.Main())
dt = XCAFDoc_DocumentTool.DimTolTool_s(doc.Main())
free = Sequence_TDF_Label()
st.GetFreeShapes(free)
part = free.Value(1)
shape = st.GetShape_s(part)

def cyl_faces(diameter):
    out = []
    ex = TopExp_Explorer(shape, TopAbs_FACE)
    while ex.More():
        f = TopoDS.Face(ex.Current())
        s = BRepAdaptor_Surface(f)
        if s.GetType() == GeomAbs_Cylinder and abs(2 * s.Cylinder().Radius() - diameter) < 1e-6:
            out.append(f)
        ex.Next()
    return out

for spec in specs:
    d, cls = spec.split(":")
    d = float(d)
    letter = cls.rstrip("0123456789")
    grade = int(cls[len(letter):])
    faces = cyl_faces(d)
    assert faces, f"no Ø{d} cylinder"
    for f in faces:
        fl = st.AddSubShape(part, f)
        assert not fl.IsNull()
        dl = dt.AddDimension()
        dt.SetDimension(fl, dl)
        att = XCAFDoc_Dimension.Set_s(dl)
        o = XCAFDimTolObjects_DimensionObject()
        o.SetType(XCAFDimTolObjects_DimensionType_Size_Diameter)
        o.SetValue(d)
        o.SetClassOfTolerance(letter.isupper(),
            getattr(X, "XCAFDimTolObjects_DimensionFormVariance_" + letter.upper()),
            # OCCT's writer puts (enum value + 1) in LIMITS_AND_FITS.grade, two above the IT
            # number (STEPCAFControl_GDTProperty::GetLimitsAndFits); its reader and NIST's
            # STEP File Analyzer take the grade as the IT number. Pass two below it.
            getattr(X, f"XCAFDimTolObjects_DimensionGrade_IT{grade - 2}"))
        att.SetObject(o)
        print(f"Ø{d} {cls}: face dimension written")

Interface_Static.SetIVal_s("write.step.schema", 5)  # AP242
w = STEPCAFControl_Writer()
w.SetDimTolMode(True)
assert w.Transfer(doc, STEPControl_AsIs)
assert w.Write(dst) == IFSelect_RetDone
print("wrote", dst)
