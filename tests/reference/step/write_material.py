"""Writes `collar_shaft_material_occt.step`: the collar shaft as a part of the material C45
with a density, by Open CASCADE's own material tool (XCAFDoc_MaterialTool) and STEP writer.

    pip install cadquery-ocp
    python3 write_material.py ../../../assets/models/collar_shaft.step
"""

import sys
from pathlib import Path

from OCP.Interface import Interface_Static
from OCP.STEPCAFControl import STEPCAFControl_Reader, STEPCAFControl_Writer
from OCP.STEPControl import STEPControl_AsIs
from OCP.TCollection import TCollection_ExtendedString, TCollection_HAsciiString
from OCP.collections import Sequence_TDF_Label
from OCP.TDocStd import TDocStd_Document
from OCP.XCAFDoc import XCAFDoc_DocumentTool

doc = TDocStd_Document(TCollection_ExtendedString("XmlOcaf"))
reader = STEPCAFControl_Reader()
reader.ReadFile(sys.argv[1])
reader.Transfer(doc)
shapes = XCAFDoc_DocumentTool.ShapeTool_s(doc.Main())
materials = XCAFDoc_DocumentTool.MaterialTool_s(doc.Main())
free = Sequence_TDF_Label()
shapes.GetFreeShapes(free)
text = TCollection_HAsciiString
material = materials.AddMaterial(
    text("C45"), text("Carbon steel"), 7.85, text("density measure"), text("POSITIVE_RATIO_MEASURE")
)
for i in range(1, free.Length() + 1):
    materials.SetMaterial(free.Value(i), material)
Interface_Static.SetCVal_s("write.step.schema", "AP214IS")
writer = STEPCAFControl_Writer()
writer.SetMaterialMode(True)
writer.Transfer(doc, STEPControl_AsIs)
out = Path(__file__).with_name("collar_shaft_material_occt.step")
writer.Write(str(out))
