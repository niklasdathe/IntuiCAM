#!/usr/bin/env python3
"""Measure the STEP files of the template parts with Open CASCADE (offline, no part of any build).

    pip install cadquery-ocp
    INTUI_WRITE_PROFILE_STEP=/tmp/parts cargo test -p intuicam-io --test profile_step
    python3 scripts/profile_occ.py /tmp/parts > tests/reference/profile/occ.json

Each face is given in the words of `shape` in docs/format/common.schema.json. Side and bulge come
from the outward normal of the face, its ends from its edges.
"""
import json
import math
import sys
from pathlib import Path

from OCP.BRepAdaptor import BRepAdaptor_Curve, BRepAdaptor_Surface
from OCP.BRepCheck import BRepCheck_Analyzer
from OCP.BRepGProp import BRepGProp
from OCP.GeomAbs import GeomAbs_Cone, GeomAbs_Cylinder, GeomAbs_Plane, GeomAbs_Torus
from OCP.gp import gp_Pnt, gp_Vec
from OCP.GProp import GProp_GProps
from OCP.STEPControl import STEPControl_Reader
from OCP.TopAbs import TopAbs_EDGE, TopAbs_FACE, TopAbs_REVERSED, TopAbs_SOLID
from OCP.TopExp import TopExp_Explorer
from OCP.TopoDS import TopoDS


def every(shape, kind):
    found = TopExp_Explorer(shape, kind)
    while found.More():
        yield found.Current()
        found.Next()


def zr(p):
    return p.Z(), math.hypot(p.X(), p.Y())


def face_shape(face):
    surface = BRepAdaptor_Surface(face)
    u = (surface.FirstUParameter() + surface.LastUParameter()) / 2
    v = (surface.FirstVParameter() + surface.LastVParameter()) / 2
    p, du, dv = gp_Pnt(), gp_Vec(), gp_Vec()
    surface.D1(u, v, p, du, dv)
    n = du.Crossed(dv)
    if face.Orientation() == TopAbs_REVERSED:
        n.Reverse()
    n.Normalize()
    # the two ends of the section, from the edges; a seam passes both
    ends = set()
    for e in every(face, TopAbs_EDGE):
        c = BRepAdaptor_Curve(TopoDS.Edge(e))
        for t in (c.FirstParameter(), c.LastParameter()):
            z, r = zr(c.Value(t))
            ends.add((round(z, 6) + 0.0, round(2 * r, 6) + 0.0))
    ends = sorted(ends)
    kind = surface.GetType()
    if kind == GeomAbs_Plane:
        diameters = sorted(d for _, d in ends)
        return {
            "kind": "face",
            "z_mm": ends[0][0],
            "towards": "front" if n.Z() > 0 else "back",
            "inner_diameter_mm": diameters[0] if len(diameters) > 1 else 0,
            "outer_diameter_mm": diameters[-1],
        }
    back, front = ends
    radial = (n.X() * p.X() + n.Y() * p.Y()) / math.hypot(p.X(), p.Y())
    out = {"side": "outer" if radial > 0 else "inner"}
    points = {
        "front": {"z_mm": front[0], "diameter_mm": front[1]},
        "back": {"z_mm": back[0], "diameter_mm": back[1]},
    }
    if kind == GeomAbs_Cylinder:
        d = round(2 * surface.Cylinder().Radius(), 6)
        return {"kind": "cylinder", **out, "diameter_mm": d,
                "z_front_mm": front[0], "z_back_mm": back[0]}
    if kind == GeomAbs_Cone:
        return {"kind": "cone", **out, **points}
    if kind == GeomAbs_Torus:
        torus = surface.Torus()
        z, r = zr(p)
        away = (z - torus.Location().Z()) * n.Z() + (r - torus.MajorRadius()) * radial
        return {"kind": "round", **out, "radius_mm": round(torus.MinorRadius(), 6),
                "bulge": "out" if away > 0 else "in", **points}
    raise SystemExit(f"a face of another kind: {kind}")


def measure(path):
    reader = STEPControl_Reader()
    if int(reader.ReadFile(str(path))) != 1:
        raise SystemExit(f"{path}: not read")
    reader.TransferRoots()
    shape = reader.OneShape()
    props = GProp_GProps()
    # to 1e-9 of the volume
    BRepGProp.VolumeProperties_s(shape, props, 1e-9)
    return {
        "valid": BRepCheck_Analyzer(shape).IsValid(),
        "solids": len(list(every(shape, TopAbs_SOLID))),
        "volume_mm3": round(props.Mass(), 6),
        "faces": [face_shape(TopoDS.Face(f)) for f in every(shape, TopAbs_FACE)],
    }


if __name__ == "__main__":
    parts = sorted(Path(sys.argv[1]).glob("*.step"))
    print(json.dumps({p.stem: measure(p) for p in parts}, indent=1))
