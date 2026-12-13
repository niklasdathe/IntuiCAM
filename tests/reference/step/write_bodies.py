# Writes collar_shaft_bodies_fits_occt.step: the collar shaft of collar_shaft_fits_occt.step
# cut by the planes z = -12 (through the Ø20 cylinder and the drill-point cone) and z = -30
# (the Ø20/Ø30 shoulder) into three touching solids, written by Open CASCADE as one compound
# shape (XDE, STEPCAFControl_Writer, AP242) with the same ISO 286 classes as write_fits.py
# puts on the one-body file: Ø20 h6 on every Ø20 cylindrical face, Ø12 H7 on the bore.
# Usage: python write_bodies.py
from OCP.STEPControl import STEPControl_Reader, STEPControl_AsIs
from OCP.STEPCAFControl import STEPCAFControl_Writer
from OCP.BRepPrimAPI import BRepPrimAPI_MakeBox
from OCP.BRepAlgoAPI import BRepAlgoAPI_Common
from OCP.BRep import BRep_Builder
from OCP.TopoDS import TopoDS_Compound, TopoDS
from OCP.TopExp import TopExp_Explorer
from OCP.TopAbs import TopAbs_SOLID, TopAbs_FACE
from OCP.BRepAdaptor import BRepAdaptor_Surface
from OCP.GeomAbs import GeomAbs_Cylinder
from OCP.gp import gp_Pnt
from OCP.GProp import GProp_GProps
from OCP.BRepGProp import BRepGProp
from OCP.TDocStd import TDocStd_Document
from OCP.TCollection import TCollection_ExtendedString
from OCP.XCAFDoc import XCAFDoc_DocumentTool, XCAFDoc_Dimension
from OCP.XCAFDimTolObjects import (XCAFDimTolObjects_DimensionObject,
    XCAFDimTolObjects_DimensionType_Size_Diameter)
import OCP.XCAFDimTolObjects as X
from OCP.Interface import Interface_Static
from OCP.IFSelect import IFSelect_RetDone

rd = STEPControl_Reader()
assert rd.ReadFile("collar_shaft_fits_occt.step") == 1 and rd.TransferRoots() > 0
part = rd.OneShape()
b = BRep_Builder(); comp = TopoDS_Compound(); b.MakeCompound(comp)
total = 0.0
for z0, z1 in [(-12.0, 5.0), (-30.0, -12.0), (-65.0, -30.0)]:
    box = BRepPrimAPI_MakeBox(gp_Pnt(-40, -40, z0), gp_Pnt(40, 40, z1)).Shape()
    piece = BRepAlgoAPI_Common(part, box).Shape()
    ex = TopExp_Explorer(piece, TopAbs_SOLID)
    n = 0
    while ex.More():
        s = TopoDS.Solid(ex.Current()); b.Add(comp, s); n += 1
        g = GProp_GProps(); BRepGProp.VolumeProperties_s(s, g); total += g.Mass()
        ex.Next()
    assert n == 1, (z0, n)
print("volume of the three solids", total)

doc = TDocStd_Document(TCollection_ExtendedString("XmlOcaf"))
st = XCAFDoc_DocumentTool.ShapeTool_s(doc.Main())
dt = XCAFDoc_DocumentTool.DimTolTool_s(doc.Main())
label = st.AddShape(comp, False)

def cyl_faces(diameter):
    out = []
    ex = TopExp_Explorer(comp, TopAbs_FACE)
    while ex.More():
        f = TopoDS.Face(ex.Current())
        s = BRepAdaptor_Surface(f)
        if s.GetType() == GeomAbs_Cylinder and abs(2 * s.Cylinder().Radius() - diameter) < 1e-6:
            out.append(f)
        ex.Next()
    return out

for d, letter, grade in [(20.0, "h", 6), (12.0, "H", 7)]:
    faces = cyl_faces(d)
    assert faces, d
    for f in faces:
        fl = st.AddSubShape(label, f)
        assert not fl.IsNull()
        dl = dt.AddDimension()
        dt.SetDimension(fl, dl)
        att = XCAFDoc_Dimension.Set_s(dl)
        o = XCAFDimTolObjects_DimensionObject()
        o.SetType(XCAFDimTolObjects_DimensionType_Size_Diameter)
        o.SetValue(d)
        # grade two below the IT number: see write_fits.py
        o.SetClassOfTolerance(letter.isupper(),
            getattr(X, "XCAFDimTolObjects_DimensionFormVariance_" + letter.upper()),
            getattr(X, f"XCAFDimTolObjects_DimensionGrade_IT{grade - 2}"))
        att.SetObject(o)
    print(f"Ø{d} {letter}{grade}: {len(faces)} face(s)")

Interface_Static.SetIVal_s("write.step.schema", 5)  # AP242
w = STEPCAFControl_Writer()
w.SetDimTolMode(True)
assert w.Transfer(doc, STEPControl_AsIs)
assert w.Write("collar_shaft_bodies_fits_occt.step") == IFSelect_RetDone
