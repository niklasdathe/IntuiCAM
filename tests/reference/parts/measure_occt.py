#!/usr/bin/env python3
"""Measures the real parts with Open CASCADE, the outside reference of `parts.json`.

    pip install cadquery-ocp==8.0.1.1
    python3 scripts/fetch_real_parts.py
    python3 tests/reference/parts/measure_occt.py [--dir target/real-parts] [--write]

Prints every part whose measures differ from the manifest; `--write` records them. Volume by
`BRepGProp` (adaptive Gauss integration, 1e-7), length and diameter from the optimal box
about the axis, `round` the share of the surface that turns about that axis. Run by hand:
Open CASCADE is a reference only and is never part of IntuiCAM.
"""
import argparse
import json
import sys
from pathlib import Path

from OCP.Bnd import Bnd_Box
from OCP.BRepAdaptor import BRepAdaptor_Surface
from OCP.BRepBndLib import BRepBndLib
from OCP.BRepBuilderAPI import BRepBuilderAPI_Transform
from OCP.BRepGProp import BRepGProp
from OCP.GeomAbs import (
    GeomAbs_Cone,
    GeomAbs_Cylinder,
    GeomAbs_Plane,
    GeomAbs_Sphere,
    GeomAbs_SurfaceOfRevolution,
    GeomAbs_Torus,
)
from OCP.gp import gp_Ax3, gp_Trsf
from OCP.GProp import GProp_GProps
from OCP.STEPControl import STEPControl_Reader
from OCP.TopAbs import TopAbs_FACE, TopAbs_SOLID
from OCP.TopExp import TopExp_Explorer
from OCP.TopoDS import TopoDS

# types some of the calls above return, which OCP only knows once their module is loaded
import OCP.Adaptor3d  # noqa: F401
import OCP.BRep  # noqa: F401
import OCP.Geom  # noqa: F401
import OCP.GeomAdaptor  # noqa: F401
import OCP.TopLoc  # noqa: F401
import OCP.TopTools  # noqa: F401

ROOT = Path(__file__).resolve().parents[3]
MANIFEST = ROOT / "tests/reference/parts/parts.json"
ANGLE = 1e-4  # rad, two axes count as parallel
OFFSET = 2e-3  # mm, and as the same line


def axis_of(surface):
    kind = surface.GetType()
    if kind == GeomAbs_Cylinder:
        return surface.Cylinder().Axis()
    if kind == GeomAbs_Cone:
        return surface.Cone().Axis()
    if kind == GeomAbs_Torus:
        return surface.Torus().Axis()
    if kind == GeomAbs_SurfaceOfRevolution:
        return surface.AxeOfRevolution()
    return None


def off_axis(axis, point) -> float:
    return axis.Direction().XYZ().Crossed(point.XYZ().Subtracted(axis.Location().XYZ())).Modulus()


def turns_about(surface, axis) -> bool:
    own = axis_of(surface)
    if own is not None:
        return own.Direction().IsParallel(axis.Direction(), ANGLE) and off_axis(axis, own.Location()) < OFFSET
    if surface.GetType() == GeomAbs_Plane:
        return surface.Plane().Axis().Direction().IsParallel(axis.Direction(), ANGLE)
    return surface.GetType() == GeomAbs_Sphere and off_axis(axis, surface.Sphere().Location()) < OFFSET


def explore(shape, kind):
    explorer = TopExp_Explorer(shape, kind)
    while explorer.More():
        yield explorer.Current()
        explorer.Next()


def measure(path: Path) -> dict:
    reader = STEPControl_Reader()
    if reader.ReadFile(str(path)) != 1:
        raise ValueError(f"{path}: not read")
    reader.TransferRoots()
    solids = list(explore(reader.OneShape(), TopAbs_SOLID))
    if len(solids) != 1:
        raise ValueError(f"{path}: {len(solids)} solids")
    solid, props = solids[0], GProp_GProps()
    BRepGProp.VolumeProperties_s(solid, props, 1e-7)
    faces = []
    for face in explore(solid, TopAbs_FACE):
        face, area = TopoDS.Face(face), GProp_GProps()
        BRepGProp.SurfaceProperties_s(face, area)
        faces.append((BRepAdaptor_Surface(face), area.Mass()))
    best, axis = 0.0, None
    for surface, _ in faces:
        candidate = axis_of(surface)
        if candidate is not None:
            area = sum(a for s, a in faces if turns_about(s, candidate))
            if area > best:
                best, axis = area, candidate
    turned = gp_Trsf()
    turned.SetTransformation(gp_Ax3(axis.Location(), axis.Direction()))
    box = Bnd_Box()
    BRepBndLib.AddOptimal_s(BRepBuilderAPI_Transform(solid, turned, True).Shape(), box, False, False)
    low, high = box.CornerMin(), box.CornerMax()
    return {
        "volume": round(props.Mass(), 6),
        "diameter": round(max(high.X() - low.X(), high.Y() - low.Y()), 5),
        "length": round(high.Z() - low.Z(), 5),
        "round": round(best / sum(a for _, a in faces), 5),
        "faces": len(faces),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--dir", type=Path, default=ROOT / "target/real-parts")
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    manifest = json.loads(MANIFEST.read_text(encoding="utf-8"))
    changed = 0
    for part in manifest["parts"]:
        found = measure(args.dir / f"{part['id']}.step")
        if found != part.get("occt"):
            changed += 1
            print(f"{part['id']}: {found}, recorded {part.get('occt')}")
            part["occt"] = found
    print(f"{len(manifest['parts'])} parts measured, {changed} differ from the manifest")
    if args.write:
        MANIFEST.write_text(json.dumps(manifest, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    return int(changed > 0 and not args.write)


if __name__ == "__main__":
    sys.exit(main())
