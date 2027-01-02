"""Tests of the .intui format on its six example parts.

    python3 -m unittest discover -s scripts/format

Each test names what it is held against. The answers in docs/format/examples/*.answers.json
have no outside reference: that test only shows that they did not change unseen.
"""
import copy
import hashlib
import json
import math
import re
import subprocess
import tempfile
import unittest
import zipfile
from pathlib import Path

import rfc8785

import intui_format as f

ROOT = f.SCHEMAS.parents[1]
EXAMPLES = f.SCHEMAS / "examples"
ALL = sorted(p for p in EXAMPLES.iterdir() if p.is_dir())
COLLAR, TWO, SCANNED, FOREIGN, MILLED, INCH = ALL


def entries(folder, change=None):
    """An example, with `change(record)` applied to its facts."""
    e = f.read_entries(folder)
    if change:
        e.pop("manifest.json")
        r = json.loads(e["record.json"])
        change(r)
        e["record.json"] = json.dumps(r).encode()
        e["manifest.json"] = f.manifest_for(e)
    return e


def named(record, name, where="surfaces"):
    return next(i for i, v in record[where].items() if v.get("name") == name)


def by_kind(record, kind):
    return next(i for i, v in record["requirements"].items() if v["kind"] == kind)


class Files(unittest.TestCase):
    def test_every_example_is_good(self):
        # Reference: JSON Schema 2020-12, judged by the jsonschema package
        for d in f.validators().values():
            d.check_schema(d.schema)
        for folder in ALL:
            self.assertEqual(f.check(entries(folder)), [], folder.name)

    def test_canonical_json(self):
        # Reference: RFC 8785, the sample of section 3.2.2
        sample = ('{"numbers":[333333333.33333329,1E30,4.50,2e-3,0.000000000000000000000000001],'
                  '"string":"\\u20ac$\\u000F\\u000aA\'\\u0042\\u0022\\u005c\\\\\\"\\/","literals":[null,true,false]}')
        want = ('{"literals":[null,true,false],"numbers":[333333333.3333333,1e+30,4.5,0.002,1e-27],'
                '"string":"€$\\u000f\\nA\'B\\"\\\\\\\\\\"/"}')
        self.assertEqual(rfc8785.dumps(json.loads(sample)).decode(), want)

    def test_packing(self):
        # Reference: Info-ZIP's unzip reads the file; sha256sum gives the fingerprints
        with tempfile.TemporaryDirectory() as t:
            a, b = Path(t, "a.intui"), Path(t, "b.intui")
            f.pack(COLLAR, a)
            f.pack(COLLAR, b)
            self.assertEqual(a.read_bytes(), b.read_bytes())
            subprocess.run(["unzip", "-q", a, "-d", Path(t, "out")], check=True)
            m = json.loads(Path(t, "out/manifest.json").read_text())
            for n, e in m["entries"].items():
                out = subprocess.run(["sha256sum", Path(t, "out", n)], check=True, capture_output=True)
                self.assertEqual(out.stdout.decode().split()[0], e["sha256"], n)
            self.assertEqual(f.check(f.read_entries(a)), [])
            self.assertEqual(f.ask(f.read_entries(a)), f.ask(entries(COLLAR)))

    def test_fingerprint_is_of_the_facts(self):
        e = entries(TWO)
        was = f.fingerprint(e)
        less = {n: b for n, b in e.items() if not n.startswith("results/") and n != "manifest.json"}
        less["manifest.json"] = f.manifest_for(less)
        self.assertEqual(f.check(less), [])
        self.assertEqual(f.fingerprint(less), was)

    def test_refused(self):
        # Reference: the rules of docs/format/README.md, each broken on purpose
        def unknown_field(r): r["surfaces"][named(r, "collar")]["colour"] = "red"
        def dangling(r): r["links"][0]["to"] = r["id"]
        def null(r): r["part_number"] = None
        def empty(r): r["runs"] = {}
        def order(r): r["links"].reverse()
        def two_designs(r):
            r["links"] = [l for l in r["links"] if l["kind"] != "replaces"]
        def long_chamfer(r):
            d = next(d for d in r["designs"].values())
            d["pieces"][1].update(width_mm=25, angle_deg=10)
        for folder, change, says in [
                (COLLAR, unknown_field, "colour"), (COLLAR, dangling, "is no surfaces"),
                (COLLAR, null, "part_number"), (COLLAR, empty, "runs"),
                (COLLAR, order, "not in order"), (SCANNED, two_designs, "more than one design"),
                (SCANNED, long_chamfer, "fit")]:
            bad = f.check(entries(folder, change))
            self.assertTrue(any(says in b for b in bad), (change.__name__, bad))

        e = entries(COLLAR)
        e["jobs/1/collar-shaft.ngc"] += b"M2\n"
        bad = " ".join(f.check(e))
        self.assertIn("changed since it was written", bad)
        self.assertIn("not the program that was checked", bad)

    def test_bad_names_in_the_zip(self):
        for name in ("../x", "/etc/x", "a//b", "a/../b", "C:x", "a\\b"):
            e = entries(COLLAR)
            e[name] = b""
            e["manifest.json"] = f.manifest_for(e)
            self.assertTrue(f.check(e), name)

    def test_what_extensions_add_is_checked_and_named(self):
        e = entries(MILLED)
        self.assertEqual(json.loads(e["manifest.json"])["extensions_used"], ["milling"])

        def broken(r): r["surfaces"][named(r, "cross hole")]["seen"][
            next(iter(r["designs"]))]["shape"].pop("diameter_mm")
        self.assertTrue(f.check(entries(MILLED, broken)))

        # turning: one of each, and a slip in each
        ids = [f"00000000-0000-4000-8000-00000000000{i}" for i in range(3)]

        def turned(operation, roughing, angle):
            def change(r):
                r["making"]["choices"] = {
                    ids[0]: {"kind": "operation", "operation": operation, "leave_out": True},
                    ids[1]: {"kind": "operation", "operation": "contouring_rough",
                             "extensions": {"turning": {"roughing": roughing}}}}
                r["requirements"][ids[2]] = {
                    "kind": "turning:chamfer", "width_mm": 1, "angle_deg": angle, "origin": "typed",
                    "since": next(iter(r["designs"]))}
            return change
        self.assertEqual(f.check(entries(COLLAR, turned("turning:back_turning", "transverse", 45))), [])
        for slip in (("turning:back_turing", "transverse", 45), ("turning:back_turning", "across", 45),
                     ("turning:back_turning", "transverse", 95)):
            self.assertEqual(len(f.check(entries(COLLAR, turned(*slip)))), 1, slip)


class Shapes(unittest.TestCase):
    def test_collar_shaft_against_open_cascade(self):
        # Reference: Open CASCADE's section of the same STEP file
        # (tests/reference/step/collar_shaft_section_occt.json)
        occt = json.loads((ROOT / "tests/reference/step/collar_shaft_section_occt.json").read_text())
        edges = [sorted([x["a"], x["b"]]) for x in occt["edges"]]
        p = f.Part(entries(COLLAR))
        found = []
        for s in p.now().values():
            if s["kind"] == "face":
                a, b = [s["z_mm"], s["inner_diameter_mm"] / 2], [s["z_mm"], s["outer_diameter_mm"] / 2]
            elif s["kind"] == "cylinder":
                a, b = [s["z_back_mm"], s["diameter_mm"] / 2], [s["z_front_mm"], s["diameter_mm"] / 2]
            else:
                a, b = ([s[k]["z_mm"], s[k]["diameter_mm"] / 2] for k in ("back", "front"))
            near = [i for i, e in enumerate(edges)
                    if min(math.dist(a, e[0]) + math.dist(b, e[1]),
                           math.dist(a, e[1]) + math.dist(b, e[0])) < 2e-5]
            self.assertEqual(len(near), 1, s)
            found += near
        self.assertEqual(sorted(found), list(range(len(edges))))

    def test_volume(self):
        # Reference: Pappus. A Ø20 × 30 bar with a Ø8 × 10 flat-bottomed bore, a 1 × 45°
        # chamfer and a R2 edge: the chamfer takes a ring with a triangle of 1/2 mm² at
        # r = 10 - 1/3, the edge one of (1 - π/4)·R² whose centroid is R·(10 - 3π)/(12 - 3π)
        # inside the corner.
        def z(v): return {"z_mm": v}
        pieces = [{"kind": "face", **z(0)}, {"kind": "chamfer", "width_mm": 1, "angle_deg": 45},
                  {"kind": "cylinder", "diameter_mm": 20}, {"kind": "round", "radius_mm": 2},
                  {"kind": "face", **z(-30)}, {"kind": "axis"}, {"kind": "face", **z(-10)},
                  {"kind": "cylinder", "diameter_mm": 8}]
        r = 2.0
        want = (math.pi * (100 * 30 - 16 * 10) - 2 * math.pi * (10 - 1 / 3) / 2
                - 2 * math.pi * (1 - math.pi / 4) * r * r
                * (10 - r * (10 - 3 * math.pi) / (12 - 3 * math.pi)))
        self.assertAlmostEqual(f.volume(pieces), want, delta=1e-3)
        self.assertLess(f.volume(pieces[::-1]), 0)

    def test_an_unseen_stretch_of_a_tube(self):
        # Reference: geometry. On the way back through the bore its rear place comes first.
        p = {"z_mm": -5, "diameter_mm": 8}, {"z_mm": -25, "diameter_mm": 8}
        loop = f.outline([
            {"kind": "face", "z_mm": 0}, {"kind": "cylinder", "diameter_mm": 20},
            {"kind": "face", "z_mm": -30}, {"kind": "cylinder", "diameter_mm": 8},
            {"kind": "unseen", "front": p[0], "back": p[1]}, {"kind": "cylinder", "diameter_mm": 8}])
        self.assertEqual(loop[4][1:3], ((-25, 8), (-5, 8)))

    def test_without_a_drawing_the_latest_counts(self):
        # Reference: docs/format/README.md, "Surfaces"
        job, scan = "55ecfaf5-566a-5ac6-93e0-62826efad10d", "2cfe2534-a25d-5031-8bb2-181b3ce40208"
        def scanned(r):
            seen = r["surfaces"][named(r, "thin end")]["seen"]
            seen[scan] = copy.deepcopy(seen[job])
            seen[scan]["shape"]["diameter_mm"] = 15.98
        def rerun(r):
            scanned(r)
            r["inspections"][scan]["at"] = "2027-01-02T10:00:00Z"
            next(iter(r["runs"].values()))["ended"] = "2027-01-02T11:00:00Z"
        for change, want in ((scanned, 15.98), (rerun, 16)):
            p = f.Part(entries(FOREIGN, change))
            self.assertEqual(p.now()[named(p.record, "thin end")]["diameter_mm"], want)

    def test_a_diameter_changes_and_the_rest_follows(self):
        # Reference: the drawing. Only the number of the rear seat differs between the two
        # designs; the faces beside it reach down to the new diameter by themselves.
        p = f.Part(entries(SCANNED))
        old, new = (p.shapes(d) for d in p.designs())
        r = p.record
        wall, seat = named(r, "groove back wall"), named(r, "rear seat")
        self.assertEqual((old[wall]["outer_diameter_mm"], new[wall]["outer_diameter_mm"]), (19.992, 19))
        self.assertEqual((old[seat]["z_front_mm"], new[seat]["z_front_mm"]), (-24.01, -24.01))


class Questions(unittest.TestCase):
    def test_answers(self):
        # No outside reference: a regression test
        for folder in ALL:
            want = json.loads((EXAMPLES / f"{folder.name}.answers.json").read_text())
            self.assertEqual(f.ask(entries(folder)), want, folder.name)

    def test_one_of_two_equal_diameters(self):
        # Reference: issue #736. Both are Ø20 h6, only one carries the bearing.
        a = f.ask(entries(COLLAR))
        self.assertEqual(a["rear seat"]["wanted"], ["bearing (typed)", "diameter h6 (drawing)"])
        self.assertEqual(a["front seat"]["wanted"], ["diameter h6 (drawing)"])

    def test_lines_say_what_the_program_cuts(self):
        # Reference: the program itself. A cylinder turned by a tool whose programmed point is
        # its lowest (X) point gets the X its line is on: the drawn size in a first clamping
        # that leaves a thread's crest for the second, the expected one else.
        for folder in (COLLAR, TWO, SCANNED, MILLED, INCH):
            p = f.Part(entries(folder))
            for path, j, setup, prog, step, lines in p.steps():
                if step["operation"] != "contouring_finish" or step["side"] != "outer":
                    continue
                text = p.entries[str(Path(path).parent / prog["file"])].decode().split("\n")
                near = {}
                for l in lines:
                    for s in l.get("finishes", []):
                        js = j["surfaces"][s]
                        if js["shape"]["kind"] != "cylinder" or "expected" not in js:
                            continue
                        # the X the tool stands at, and those of the lines themselves
                        first = next(n for n in range(l["first"], 0, -1) if self.x_of(text[n - 1]))
                        for n in (first, *range(l["first"], l["last"] + 1)):
                            for d in (js["expected"][0]["value_mm"], js["shape"]["diameter_mm"]):
                                near.setdefault(js["name"], []).extend(
                                    abs(x - d) for x in self.x_of(text[n - 1]))
                for name, off in near.items():
                    self.assertLess(min(off), 0.002, (folder.name, name))
                self.assertTrue(near)

    @staticmethod
    def x_of(line):
        return [float(x) for x in re.findall(r"X(-?[\d.]+)", re.sub(r"\(.*?\)", "", line))]

    def test_nobody_makes_what_is_not_turned(self):
        a = f.ask(entries(MILLED))
        for s in ("flat", "cross hole"):
            self.assertEqual(a[s]["made_by"], ["nothing"])
            self.assertIn("does not know", a[s]["is"])

    def test_a_part_that_exists_is_kept(self):
        # Reference: issue #736: every face is to be kept until someone says otherwise
        a = f.ask(entries(SCANNED))
        kept = {s for s, v in a.items() if any("stays as it is" in w for w in v.get("wanted", []))}
        self.assertEqual(set(a) - kept, {"rear seat"})

    def test_inch_tolerances(self):
        # Reference: 25.4 mm to the inch (ISO 80000-3), on the text of the drawing
        r = json.loads(entries(INCH)["record.json"])
        for q in r["requirements"].values():
            if m := re.search(r"±(\.\d+)$", q.get("as_written", "")):
                self.assertAlmostEqual(q["tolerance"]["upper_mm"], float(m[1]) * 25.4, places=9)
                self.assertAlmostEqual(q["tolerance"]["lower_mm"], -float(m[1]) * 25.4, places=9)


class OutOfDate(unittest.TestCase):
    """What a change makes out of date. Reference: issue #735, a changed size marks exactly
    the steps that are out of date; which ones touch the surface is read off the job."""

    def stale(self, folder, change=None):
        p = f.Part(entries(folder, change))
        out = set()
        for _, _, _, _, st, ls in p.steps():
            cut = {x for l in ls for x in l.get("finishes", []) + l.get("roughs", [])}
            if p.out_of_date(st, cut):
                out.add(st["id"])
        return out

    def cutting(self, folder, surface):
        p = f.Part(entries(folder))
        s = named(p.record, surface)
        return {st["id"] for *_, st, ls in p.steps()
                if any(s in l.get("finishes", []) + l.get("roughs", []) for l in ls)}

    def test_as_made_nothing_is(self):
        for folder in (COLLAR, TWO, SCANNED, FOREIGN, MILLED):
            self.assertEqual(self.stale(folder), set(), folder.name)

    def test_names_and_texts_do_not_count(self):
        def rename(r):
            r["name"] = "x"
            r["surfaces"][named(r, "bore")]["name"] = "y"
            r["requirements"][by_kind(r, "size")]["as_written"] = "z"
        self.assertEqual(self.stale(COLLAR, rename), set())

    def test_a_new_requirement_on_one_surface(self):
        def finer(r):
            i = "00000000-0000-4000-8000-000000000001"
            r["requirements"][i] = {"kind": "finish", "parameter": "Ra", "max_um": 0.4,
                                    "origin": "typed", "since": next(iter(r["designs"]))}
            r["links"].append({"kind": "constrains", "from": i, "to": named(r, "bore")})
            r["links"].sort(key=f.link_key)
        self.assertEqual(f.check(entries(COLLAR, finer)), [])
        stale = self.stale(COLLAR, finer)
        self.assertEqual(stale, self.cutting(COLLAR, "bore"))
        self.assertTrue(stale)

    def test_a_changed_tolerance(self):
        def wider(r):
            for q in r["requirements"].values():
                if q.get("tolerance") == {"class": "H7"}:
                    q["tolerance"] = {"class": "H8"}
        self.assertEqual(self.stale(COLLAR, wider), self.cutting(COLLAR, "bore"))

    def test_a_changed_drawing(self):
        # Reference: drawing B cuts a groove into the seat and narrows the tolerance of the
        # flange; the two end faces are as before, and facing and parting off touch only them
        p = f.Part(entries(INCH))
        stale = self.stale(INCH)
        ops = {st["operation"]: st["id"] in stale for *_, st, _ in p.steps()}
        self.assertEqual(ops, {"facing_rough": False, "contouring_rough": True,
                               "facing_finish": False, "contouring_finish": True, "cutting_in": False})


if __name__ == "__main__":
    unittest.main()
