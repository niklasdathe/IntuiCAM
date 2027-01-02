"""Writes the shaft of the identity tests in its versions with SolidCraft, and copies of two of
them with Open CASCADE. Usage: make.py <solidcraft-cli>; needs `pip install cadquery-ocp`.

Each version is the same SolidCraft design after an edit, so that the names SolidCraft gives the
faces say which face is which, before and after."""
import json, pathlib, subprocess, sys, tempfile

HERE = pathlib.Path(__file__).parent
SIZES = {"seat": "20 mm", "collar": "30 mm", "front": "21 mm", "wide": "12 mm", "bore": "8 mm",
         "chamfer": "1 mm", "groove": "10 mm"}


def profile(name, points, **revolve):
    return [
        {"command": "sketch.create", "params": {"name": name, "plane": "XZ"}},
        {"command": "sketch.line", "params": {"closed": True, "points": points}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.revolve", "params": {"sketch": name, "axis": "Z", "angle": "360 deg", "name": name, **revolve}},
    ]


# sketch z runs into the part: the front face is at z = 0, the chuck at +60
OUTLINE = [["0", "0"], ["seat/2 - chamfer", "0"], ["seat/2", "-chamfer"], ["seat/2", "-front"], ["collar/2", "-front"],
           ["collar/2", "-front - wide"], ["seat/2", "-front - wide"], ["seat/2", "-60"], ["0", "-60"]]
BORE = [["0", "0"], ["bore/2", "0"], ["bore/2", "-15"], ["0", "-15"]]
GROOVE = [["8.5", "-groove"], ["12", "-groove"], ["12", "-groove - 3"], ["8.5", "-groove - 3"]]

CUT = {"operation": "cut", "targets": ["Shaft"]}
VERSIONS = {  # changed sizes, and whether the groove is there
    "a": ({}, False),
    "groove": ({}, True),
    "groove-moved": ({"groove": "12 mm"}, True),
    "collar": ({"collar": "34 mm"}, False),
    "longer": ({"front": "26 mm"}, False),
    "seat": ({"seat": "19 mm"}, False),
    "many": ({"collar": "33 mm", "front": "24 mm", "bore": "9 mm", "chamfer": "1.5 mm"}, True),
}


def solidcraft(cli):
    for name, (changed, groove) in VERSIONS.items():
        sizes = {**SIZES, **changed}
        steps = [{"command": "parameters.add", "params": {"name": k, "expression": v}} for k, v in sizes.items()]
        steps += profile("Outline", OUTLINE, body_name="Shaft") + profile("Bore", BORE, **CUT)
        if groove:
            steps += profile("Groove", GROOVE, **CUT)
        out = HERE / f"{name}_solidcraft.step"
        steps.append({"command": "file.export_step", "params": {"path": str(out), "persistent_face_names": True}})
        with tempfile.TemporaryDirectory() as tmp:
            script = pathlib.Path(tmp, "run.json")
            script.write_text(json.dumps({"commands": steps}))
            subprocess.run([cli, "run", str(script), "--param-check", "strict", "--quiet"], check=True)


def open_cascade():
    from OCP.STEPControl import STEPControl_Reader, STEPControl_Writer, STEPControl_AsIs
    from OCP.BRepBuilderAPI import BRepBuilderAPI_Transform
    from OCP.gp import gp_Trsf, gp_Ax1, gp_Pnt, gp_Dir, gp_Vec

    half_turn, move = gp_Trsf(), gp_Trsf()
    half_turn.SetRotation(gp_Ax1(gp_Pnt(0, 0, 0), gp_Dir(1, 0, 0)), 3.141592653589793)
    move.SetTranslation(gp_Vec(5, 7, 11))
    for name, trsf, to in [("a", gp_Trsf(), "a_occt"), ("groove", gp_Trsf(), "groove_occt"),
                           ("groove", move.Multiplied(half_turn), "groove_elsewhere_occt")]:
        r = STEPControl_Reader()
        r.ReadFile(str(HERE / f"{name}_solidcraft.step"))
        r.TransferRoots()
        shape = BRepBuilderAPI_Transform(r.OneShape(), trsf, True).Shape()
        w = STEPControl_Writer()
        w.Transfer(shape, STEPControl_AsIs)
        w.Write(str(HERE / f"{to}.step"))


if __name__ == "__main__":
    solidcraft(sys.argv[1])
    open_cascade()
