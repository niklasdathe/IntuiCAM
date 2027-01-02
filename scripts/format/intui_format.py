"""Reads .intui files as docs/format/README.md describes them: checks one, answers the
questions of issue #761 from it alone, packs a folder into a file.

    python3 scripts/format/intui_format.py check  FILE...     # a folder or an .intui file
    python3 scripts/format/intui_format.py ask    FILE        # every surface and what is known of it
    python3 scripts/format/intui_format.py pack   FOLDER OUT.intui

For checking the format, not for IntuiCAM itself. Needs `jsonschema` and `rfc8785`.
"""
import hashlib
import json
import math
import re
import sys
import zipfile
from pathlib import Path

import rfc8785
from jsonschema import Draft202012Validator
from referencing import Registry, Resource

SCHEMAS = Path(__file__).resolve().parents[2] / "docs" / "format"
DRAFT = 1  # the state of version 1 the schemas describe
WRITER = {"name": "intui_format.py", "version": "1"}
MEDIA = {".json": "application/json", ".intuijob": "application/json", ".ngc": "text/plain",
         ".step": "model/step", ".png": "image/png"}
MAX_BYTES = 256 * 2**20  # of one entry
TOL = 1e-6  # mm
COLLECTIONS = ("designs", "surfaces", "requirements", "pieces", "runs", "inspections",
               "measurements")
# link kind: (collections it may start at, collections it may end at)
LINKS = {
    "constrains": (("requirements",), ("surfaces",)),
    "refers_to": (("requirements",), ("requirements",)),
    "steers": (("choices",), ("surfaces",)),
    "replaces": (("designs", "surfaces"), ("designs", "surfaces")),
    "comes_from": (("designs",), ("inspections", "jobs")),
    "measures": (("measurements",), ("surfaces", "requirements")),
}


class Bad(Exception):
    """The file is refused."""


# --- the ZIP -----------------------------------------------------------------------------


def read_entries(path):
    """Every entry of an .intui file or of an unpacked folder, by name."""
    path = Path(path)
    if path.is_dir():
        out = {p.relative_to(path).as_posix(): p.read_bytes()
               for p in sorted(path.rglob("*")) if p.is_file()}
        out.setdefault("manifest.json", manifest_for(out))
        return out
    out = {}
    with zipfile.ZipFile(path) as z:
        for i in z.infolist():
            # ISO/IEC 21320-1: stored or deflated, not encrypted
            if i.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED) or i.flag_bits & 1:
                raise Bad(f"{i.filename}: packed in a way this format does not allow")
            if i.filename in out:
                raise Bad(f"{i.filename}: twice in the file")
            if i.file_size > MAX_BYTES:
                raise Bad(f"{i.filename}: too large")
            out[i.filename] = z.read(i)
    if "manifest.json" not in out:
        raise Bad("no manifest.json: not an .intui file")
    return out


def canonical(value):
    return rfc8785.dumps(value)


def manifest_for(entries):
    """The manifest of `entries`; the extensions are read off the facts."""
    used = set()
    if "record.json" in entries:
        extensions_in(json.loads(entries["record.json"]), used)
    m = {"format": "intui", "version": 1, "draft": DRAFT, "writer": WRITER, "entries": {
        n: {"sha256": hashlib.sha256(b).hexdigest(), "bytes": len(b),
            "media_type": MEDIA.get(Path(n).suffix, "application/octet-stream")}
        for n, b in entries.items() if n != "manifest.json"}}
    if used:
        m["extensions_used"] = sorted(used)
    return canonical(m)


def extensions_in(value, found):
    if isinstance(value, dict):
        kinds = [value.get("kind"), value.get("operation")]
        found.update(k.split(":")[0] for k in kinds if isinstance(k, str) and ":" in k)
        found.update(value.get("extensions", {}))
        value = value.values()
    elif not isinstance(value, list):
        return
    for v in value:
        extensions_in(v, found)


def fingerprint(entries):
    """Of the part: the facts only, so neither the ZIP, the writer, results nor picture count."""
    m = json.loads(entries["manifest.json"])["entries"]
    return "sha256:" + hashlib.sha256(canonical(
        {n: e["sha256"] for n, e in m.items()
         if not n.startswith("results/") and n != "preview.png"})).hexdigest()


def pack(folder, out):
    entries = read_entries(folder)
    entries.pop("manifest.json")
    for n in entries:
        if n.endswith((".json", ".intuijob")) and not n.startswith("scans/"):
            entries[n] = canonical(json.loads(entries[n]))
    entries = {"manifest.json": manifest_for(entries), **dict(sorted(entries.items()))}
    with zipfile.ZipFile(out, "w") as z:
        for n, b in entries.items():
            i = zipfile.ZipInfo(n, (1980, 1, 1, 0, 0, 0))
            i.external_attr = 0o644 << 16
            z.writestr(i, b, zipfile.ZIP_STORED if n == "manifest.json" else zipfile.ZIP_DEFLATED)


# --- the turned outline ------------------------------------------------------------------


def line_of(p):
    """A piece as a line in (z, d): a point and a direction."""
    k = p["kind"]
    if k == "face":
        return (p["z_mm"], 0.0), (0.0, 1.0)
    if k in ("cylinder", "axis"):
        return (0.0, p.get("diameter_mm", 0.0)), (1.0, 0.0)
    a, b = point(p["front"]), point(p["back"])
    return a, (b[0] - a[0], b[1] - a[1])


def point(p):
    return (p["z_mm"], p["diameter_mm"])


def meet(a, b):
    (p, u), (q, v) = line_of(a), line_of(b)
    det = u[0] * -v[1] + v[0] * u[1]
    if abs(det) < 1e-12:
        raise Bad(f"the {a['kind']} and the {b['kind']} beside each other never meet")
    dz, dd = q[0] - p[0], q[1] - p[1]
    t = (dz * -v[1] + v[0] * dd) / det
    return (p[0] + t * u[0], p[1] + t * u[1])


def unseen_ends(pieces, main, i):
    """The places of the unseen piece `i` in the order of the loop. Each lies on the neighbour it
    touches; if both lie on both, as in the middle of a cylinder, the faces before and after say
    which way the loop runs."""
    def off(p, q):
        if q["kind"] == "unseen":
            return 0.0
        (z, d), (uz, ud) = line_of(q)
        return abs(uz * (p[1] - d) - ud * (p[0] - z)) / math.hypot(uz, ud)

    k = main.index(i)
    around = [pieces[main[(k + j) % len(main)]] for j in range(1, len(main))]
    f, b = point(pieces[i]["front"]), point(pieces[i]["back"])
    onward = off(f, around[-1]) + off(b, around[0])
    back = off(b, around[-1]) + off(f, around[0])
    if abs(onward - back) < TOL:
        faces = [p["z_mm"] for p in around if p["kind"] == "face"]
        return (b, f) if faces and faces[0] > faces[-1] else (f, b)
    return (f, b) if onward < back else (b, f)


def outline(pieces):
    """`[(piece, start, end, centre)]` in order, points as (z, d); `centre` only of arcs."""
    known = [p for p in pieces if ":" not in p["kind"]]
    if len(known) != len(pieces):
        raise Bad("the outline has a piece of an extension")
    main = [i for i, p in enumerate(pieces) if p["kind"] not in ("chamfer", "round")]
    ends = {}
    for a, b in zip(main, main[1:] + main[:1]):
        pa, pb = pieces[a], pieces[b]
        if pa["kind"] == "unseen" or pb["kind"] == "unseen":
            i, first = (b, True) if pb["kind"] == "unseen" else (a, False)
            c = unseen_ends(pieces, main, i)[0 if first else 1]
        else:
            c = meet(pa, pb)
        ends[a, b] = c
    start, end = {}, {}
    extra = {}
    for (a, b), c in ends.items():
        between = range(a + 1, b if b > a else len(pieces))
        between = [i for i in between if i < len(pieces)]
        if b < a:
            between = list(range(a + 1, len(pieces))) + list(range(0, b))
        if len(between) > 1:
            raise Bad("more than one chamfer or radius on one edge")
        end[a] = start[b] = c
        extra[a, b] = (between[0] if between else None, c)
    for (a, b), (i, c) in extra.items():
        if i is None:
            continue
        p = pieces[i]
        # away from the corner along both neighbours, in real lengths (z, r)
        va, vb = unit(start[a], c), unit(end[b], c)
        if p["kind"] == "chamfer":
            legs = {"cylinder": p["width_mm"],
                    "face": p["width_mm"] * math.tan(math.radians(p["angle_deg"]))}
            if {pieces[a]["kind"], pieces[b]["kind"]} != set(legs):
                raise Bad("a chamfer lies between a cylinder and a face; elsewhere use a cone")
            la, lb, centre = legs[pieces[a]["kind"]], legs[pieces[b]["kind"]], None
        else:
            half = math.acos(max(-1.0, min(1.0, va[0] * vb[0] + va[1] * vb[1]))) / 2
            la = lb = p["radius_mm"] / math.tan(half)
            m = (va[0] + vb[0], va[1] + vb[1])
            s = p["radius_mm"] / math.sin(half) / math.hypot(*m)
            centre = (c[0] + m[0] * s, c[1] + 2 * m[1] * s)
        end[a] = (c[0] + va[0] * la, c[1] + 2 * va[1] * la)
        start[b] = (c[0] + vb[0] * lb, c[1] + 2 * vb[1] * lb)
        start[i], end[i] = end[a], start[b]
        p = dict(p, centre=centre)
        extra[a, b] = (i, centre)
    centres = {i: c for i, c in extra.values() if i is not None and pieces[i]["kind"] == "round"}
    out = [(p, start[i], end[i], centres.get(i)) for i, p in enumerate(pieces)]
    for p, a, b, _ in out:
        if min(a[1], b[1]) < -TOL:
            raise Bad(f"the {p['kind']} goes beyond the axis")
        if math.dist(a, b) < TOL:
            raise Bad(f"nothing is left of a {p['kind']}")
        # a piece turned round means that its neighbours swallowed it
        i = pieces.index(p)
        if i in main and p["kind"] in ("cylinder", "face", "cone"):
            before = ends[main[main.index(i) - 1], i]
            after = ends[i, main[(main.index(i) + 1) % len(main)]]
            if (b[0] - a[0]) * (after[0] - before[0]) + (b[1] - a[1]) * (after[1] - before[1]) < 0:
                raise Bad(f"the chamfers or radii on a {p['kind']} do not fit on it")
    return out


def crossing(loop):
    """The first two pieces that touch or cross and are no neighbours, else `None`. What is not
    seen has no shape that could cross another."""
    lines = []
    for i, (p, a, b, c) in enumerate(loop):
        pts = points([(p, a, b, c)]) + [(b[0], b[1] / 2)]
        lines.append([] if p["kind"] == "unseen" else list(zip(pts, pts[1:])))

    def box(segments):
        z, r = zip(*(q for s in segments for q in s))
        return min(z) - TOL, max(z) + TOL, min(r) - TOL, max(r) + TOL

    def apart(a, b):
        return a[0] > b[1] or b[0] > a[1] or a[2] > b[3] or b[2] > a[3]

    def near(p, a, b):
        dz, dr = b[0] - a[0], b[1] - a[1]
        t = ((p[0] - a[0]) * dz + (p[1] - a[1]) * dr) / (dz * dz + dr * dr)
        t = max(0.0, min(1.0, t))
        return math.hypot(p[0] - a[0] - t * dz, p[1] - a[1] - t * dr) < TOL

    def side(p, a, b):
        return (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])

    def touch(a, b, c, d):
        return (near(a, c, d) or near(b, c, d) or near(c, a, b) or near(d, a, b)
                or side(a, c, d) * side(b, c, d) < 0 and side(c, a, b) * side(d, a, b) < 0)

    for i, one in enumerate(lines):
        for j in range(i + 2, len(lines) - (i == 0)):
            if not one or not lines[j] or apart(box(one), box(lines[j])):
                continue
            here = [s for s in one if not apart(box([s]), box(lines[j]))]
            there = [s for s in lines[j] if not apart(box([s]), box(one))]
            if any(touch(*s, *t) for s in here for t in there):
                return loop[i][0], loop[j][0]
    return None


def unit(to, c):
    dz, dr = to[0] - c[0], (to[1] - c[1]) / 2
    n = math.hypot(dz, dr)
    if n < TOL:
        raise Bad("two corners of the outline fall together")
    return dz / n, dr / n


def points(loop):
    """The outline as (z, r), arcs in chords of a tenth of a degree."""
    out = []
    for p, a, b, c in loop:
        out.append((a[0], a[1] / 2))
        if c:
            r = p["radius_mm"]
            t0 = math.atan2((a[1] - c[1]) / 2, a[0] - c[0])
            t1 = math.atan2((b[1] - c[1]) / 2, b[0] - c[0])
            dt = (t1 - t0 + math.pi) % (2 * math.pi) - math.pi
            n = max(2, int(abs(math.degrees(dt)) * 10))
            out += [(c[0] + r * math.cos(t0 + dt * k / n), c[1] / 2 + r * math.sin(t0 + dt * k / n))
                    for k in range(1, n)]
    return out


def volume(pieces):
    """By Pappus; positive when the loop runs the way the format asks for."""
    pts = points(outline(pieces))
    return math.pi / 3 * sum((z0 - z1) * (r0 * r0 + r0 * r1 + r1 * r1)
                             for (z0, r0), (z1, r1) in zip(pts, pts[1:] + pts[:1]))


def profile_shapes(pieces):
    """The shape of each surface, in the words of common.schema.json."""
    out = {}
    for p, a, b, c in outline(pieces):
        if "surface" not in p:
            continue
        k = p["kind"]
        if k == "face":
            s = {"kind": "face", "z_mm": p["z_mm"], "towards": "front" if b[1] > a[1] else "back",
                 "inner_diameter_mm": min(a[1], b[1]), "outer_diameter_mm": max(a[1], b[1])}
        else:
            f, e = (a, b) if a[0] > b[0] else (b, a)
            side = "outer" if a[0] > b[0] else "inner"
            ends = {"front": {"z_mm": f[0], "diameter_mm": f[1]},
                    "back": {"z_mm": e[0], "diameter_mm": e[1]}}
            if k == "cylinder":
                s = {"kind": k, "side": side, "diameter_mm": p["diameter_mm"],
                     "z_front_mm": f[0], "z_back_mm": e[0]}
            elif k == "round":
                mid = ((a[0] + b[0]) / 2, (a[1] + b[1]) / 4)
                # outside the loop turns one way at an edge and the other way in a corner
                turn = ((b[0] - a[0]) * (c[1] / 2 - mid[1]) - (b[1] - a[1]) / 2 * (c[0] - mid[0]))
                s = {"kind": k, "side": side, "radius_mm": p["radius_mm"],
                     "bulge": "out" if turn > 0 else "in", **ends}
            else:
                s = {"kind": "cone", "side": side, **ends}
        out[p["surface"]] = tidy(s)
    return out


def tidy(v):
    """Numbers to a nanometre: below that is rounding of the sums above."""
    if isinstance(v, dict):
        return {k: tidy(x) for k, x in v.items()}
    return round(v, 6) + 0.0 if isinstance(v, float) else v


# --- the facts ---------------------------------------------------------------------------


class Part:
    def __init__(self, entries):
        self.entries = entries
        self.manifest = json.loads(entries["manifest.json"])
        self.record = json.loads(entries["record.json"])
        r = self.record
        self.of = {}  # id -> collection
        self.twice = []
        making = r.get("making", {})
        maps = [(c, r.get(c, {})) for c in COLLECTIONS]
        maps += [(c, making.get(c, {})) for c in ("tools", "choices")]
        self.jobs = {}
        for n, b in entries.items():
            if n.endswith(".intuijob"):
                j = json.loads(b)
                self.jobs[j["id"]] = (n, j)
        maps.append(("jobs", self.jobs))
        for c, m in maps:
            for i in m:
                if i in self.of:
                    self.twice.append(i)
                self.of[i] = c
        self.maps = dict(maps)
        self.links = r.get("links", [])

    def to(self, kind, start):
        return [l["to"] for l in self.links if l["kind"] == kind and l["from"] == start]

    def at(self, kind, end):
        return [l["from"] for l in self.links if l["kind"] == kind and l["to"] == end]

    def designs(self):
        """Oldest first."""
        new = [d for d in self.maps["designs"] if not self.at("replaces", d)]
        if len(new) > 1:
            raise Bad("more than one design counts: none of them replaces the other")
        out = []
        while new:
            if new[0] in out:
                raise Bad("designs replace each other in a circle")
            out.insert(0, new[0])
            new = self.to("replaces", new[0])
        return out

    def shapes(self, design):
        """Surface -> shape in `design`, without those to check and those that are gone."""
        d = self.maps["designs"].get(design, {})
        if d.get("kind") == "profile":
            return profile_shapes(d["pieces"])
        return {i: s["seen"][design]["shape"] for i, s in self.maps["surfaces"].items()
                if s.get("seen", {}).get(design, {}).get("state") == "certain"
                and "shape" in s["seen"][design]}

    def now(self):
        """The surfaces as they count: of the design, else of what was scanned or run."""
        ds = self.designs()
        if ds:
            return self.shapes(ds[-1])
        out = {}
        for i, s in self.maps["surfaces"].items():
            seen = [w for w, x in s.get("seen", {}).items()
                    if x["state"] == "certain" and "shape" in x]
            if seen:
                out[i] = s["seen"][max(seen, key=self.when)]["shape"]
        return out

    def when(self, place):
        """The later a scan or run, the more it says; without a time a scan before a job."""
        scan = self.maps["inspections"].get(place)
        times = [scan.get("at", "")] if scan else [
            r.get("ended", r.get("started", "")) for r in self.maps["runs"].values()
            if r["job"] == place]
        return max(times, default=""), scan is not None, place

    def family(self, surface):
        """The surface and those it replaced: requirements and choices on them hold for it."""
        out, new = [], [surface]
        while new:
            s = new.pop()
            if s not in out:
                out.append(s)
                new += [o for o in self.to("replaces", s) if self.of.get(o) == "surfaces"]
        return out

    def holds(self, requirement, design=None):
        """Whether a requirement holds for `design`, the newest without."""
        ds = self.designs()
        r = self.maps["requirements"][requirement]
        if not ds:
            return "until" not in r
        k = ds.index(design or ds[-1])
        return ds.index(r.get("since", ds[0])) <= k and ("until" not in r or k < ds.index(r["until"]))

    def wanted(self, surface):
        """Requirements on a surface, then those of the whole part it has none of itself."""
        fam = self.family(surface)
        own, part = [], []
        for i, r in self.maps["requirements"].items():
            if not self.holds(i):
                continue
            to = self.to("constrains", i)
            if not to:
                part.append((i, r))
            elif set(to) & set(fam):
                own.append((i, r))
        kinds = {r["kind"] for _, r in own}
        return sorted(own, key=lambda x: (x[1]["kind"], x[0])), sorted(
            (x for x in part if x[1]["kind"] not in kinds), key=lambda x: x[1]["kind"])

    # fingerprints

    def digest(self, what, shapes=None):
        """Of one fact: itself and the links that start at it, without texts for people."""
        r = self.record
        if what in ("material", "stock", "machine"):
            v = r.get(what) if what == "material" else r.get("making", {}).get(what)
            if v is None:
                return None
            return "sha256:" + hashlib.sha256(canonical(v)).hexdigest()
        kind = self.of.get(what)
        if kind == "surfaces":
            v = (self.now() if shapes is None else shapes).get(what)
        elif kind in ("requirements", "choices"):
            v = {k: x for k, x in self.maps[kind][what].items()
                 if k not in ("name", "as_written", "until")}
            links = [l for l in self.links if l["from"] == what]
            v = {"fact": v, "links": sorted(links, key=link_key)}
        else:
            v = None
        return v and "sha256:" + hashlib.sha256(canonical(v)).hexdigest()

    def inputs(self, step, surfaces):
        """What a step that cuts `surfaces` has to be made from, by the rule of the format."""
        ids = {w for w in ("material", "stock", "machine") if self.digest(w)}
        for s in surfaces:
            own, part = self.wanted(s)
            reqs = [i for i, _ in own + part]
            ids |= {s, *reqs}
            for q in reqs:
                ids |= set(self.to("refers_to", q))
        fam = {f for s in surfaces for f in self.family(s)}
        for c, v in self.maps["choices"].items():
            on = self.to("steers", c)
            if (not on or set(on) & fam) and v.get("operation", step["operation"]) == step["operation"]:
                ids.add(c)
        return {i: self.digest(i) for i in ids}

    def out_of_date(self, step, surfaces):
        """What changed since the step was made: changed, gone or new facts."""
        if "made_from" not in step:
            return []
        was, now = step["made_from"], self.inputs(step, surfaces)
        return sorted(i for i in {*was, *now} if was.get(i) != now.get(i))

    def name(self, i):
        if i in ("material", "stock", "machine"):
            return i
        v = self.maps.get(self.of.get(i), {}).get(i, {})
        if self.of.get(i) == "requirements":
            return requirement_text(self, i, v)
        return v.get("name") or v.get("label") or v.get("kind") or i

    def stays(self, surface):
        """On a part that exists: a surface whose piece says the same as before is kept."""
        stock = self.record.get("making", {}).get("stock", {})
        if stock.get("kind") != "part":
            return False

        def piece(design):
            for q in self.maps["designs"][design].get("pieces", []):
                if q.get("surface") == surface:
                    return {k: v for k, v in q.items() if k != "origin"}
            return self.shapes(design).get(surface)

        was = piece(stock["design"])
        return was is not None and was == piece(self.designs()[-1])

    def steps(self):
        """Every workingstep with its program, lines and surfaces, in order of the jobs."""
        for n, (path, j) in self.jobs.items():
            for s in j["setups"]:
                for p in s["programs"]:
                    for st in p.get("steps", []):
                        ls = [l for l in p.get("lines", []) if l.get("step") == st["id"]]
                        yield path, j, s, p, st, ls


def link_key(l):
    return (l["kind"], l["from"], l["to"])


def validators():
    docs = {p.stem.split(".")[0]: json.loads(p.read_text()) for p in SCHEMAS.glob("*.schema.json")}
    reg = Registry().with_resources([(d["$id"], Resource.from_contents(d)) for d in docs.values()])
    return {n: Draft202012Validator(d, registry=reg) for n, d in docs.items()}


def schema_errors(validator, doc, name):
    for e in validator.iter_errors(doc):
        while e.context:
            # of several alternatives, the one whose kind fits
            by = {}
            for c in e.context:
                by.setdefault(c.schema_path[0], []).append(c)
            fits = [v for v in by.values()
                    if not any(c.validator in ("const", "pattern") and list(c.path)[-1:] == ["kind"]
                               for c in v)]
            e = (fits or list(by.values()))[0][0]
        yield f"{name}: {'/'.join(map(str, e.absolute_path))}: {e.message[:200]}"


def extension_errors(value, name):
    """Objects of an extension that is described beside the format, against its own schema."""
    if isinstance(value, dict):
        ext, _, kind = str(value.get("kind", "")).partition(":")
        schema = SCHEMAS / "extensions" / f"{ext}.schema.json"
        if kind and schema.exists():
            yield from schema_errors(Draft202012Validator(json.loads(schema.read_text())), value, name)
        value = value.values()
    for v in value if not isinstance(value, (str, int, float, type(None))) else ():
        yield from extension_errors(v, name)


def check(entries):
    """Everything wrong with a file, as sentences; empty when it is good."""
    v = validators()
    bad = []
    m = json.loads(entries["manifest.json"])
    bad += schema_errors(v["manifest"], m, "manifest.json")
    if "record.json" not in entries:
        return [*bad, "no record.json"]
    bad += schema_errors(v["record"], json.loads(entries["record.json"]), "record.json")
    for n, b in entries.items():
        if n.endswith(".intuijob"):
            bad += schema_errors(v["job"], json.loads(b), n)
        elif n == "record.json":
            bad += extension_errors(json.loads(b), n)
    if bad:
        return bad

    listed = m["entries"]
    for n in {*listed, *entries} - {"manifest.json"}:
        if n not in entries:
            bad.append(f"{n}: in the manifest, not in the file")
        elif n not in listed:
            bad.append(f"{n}: not in the manifest")
        elif (hashlib.sha256(entries[n]).hexdigest(), len(entries[n])) != (
                listed[n]["sha256"], listed[n]["bytes"]):
            bad.append(f"{n}: changed since it was written")
    p = Part(entries)
    used = set()
    extensions_in(p.record, used)
    if used != set(m.get("extensions_used", [])):
        bad.append("extensions_used does not name the extensions of the record")
    if not set(m.get("extensions_required", [])) <= used:
        bad.append("extensions_required names one that is not used")
    bad += [f"{i}: given twice" for i in p.twice]
    bad += [f"{x}" for x in facts_wrong(p, entries)]
    return bad


def facts_wrong(p, entries):
    r = p.record
    if p.links != sorted(p.links, key=link_key):
        yield "the links are not in order"
    for l in p.links:
        a, b = LINKS[l["kind"]]
        for end, may in (("from", a), ("to", b)):
            if p.of.get(l[end]) not in may:
                yield f"{l['kind']}: {l[end]} is no {' or '.join(may)}"
        if l["kind"] == "replaces" and p.of.get(l["from"]) != p.of.get(l["to"]):
            yield "replaces joins two different things"
        if l["kind"] == "refers_to" and p.maps["requirements"].get(l["to"], {}).get("kind") != "datum":
            yield f"refers_to: {l['to']} is no datum"

    def need(i, kind, where):
        if p.of.get(i) != kind:
            yield f"{where}: {i} is not in {kind}"

    def file(n, where):
        if n not in entries:
            yield f"{where}: no {n} in the file"

    try:
        ds = p.designs()
    except Bad as e:
        yield str(e)
        return
    for i, d in p.maps["designs"].items():
        if i not in ds:
            yield f"design {i} is in no line with the others"
        if d["kind"] == "file":
            yield from file(d["file"], f"design {i}")
            yield from frame_wrong(d["part_frame"])
        elif d["kind"] == "profile":
            try:
                if volume(d["pieces"]) <= 0:
                    yield f"design {i}: the outline runs the wrong way round"
                elif crossed := crossing(outline(d["pieces"])):
                    yield (f"design {i}: the outline crosses or touches itself: "
                           f"the {crossed[0]['kind']} and the {crossed[1]['kind']}")
            except Bad as e:
                yield f"design {i}: {e}"
                return  # nothing else can be judged without the shape
            on = [q["surface"] for q in d["pieces"] if "surface" in q]
            if len(on) != len(set(on)):
                yield f"design {i}: a surface twice"
            for s in on:
                yield from need(s, "surfaces", f"design {i}")
            if any(q.get("origin") == "measured" for q in d["pieces"]):
                line = ds[:ds.index(i) + 1]
                if not any(p.of.get(x) == "inspections" for q in line for x in p.to("comes_from", q)):
                    yield f"design {i}: measured sizes, and no inspection they come from"
    for i, s in p.maps["surfaces"].items():
        for w in s.get("seen", {}):
            k = p.of.get(w)
            if k not in ("designs", "inspections", "jobs"):
                yield f"surface {i}: seen in {w}, which does not exist"
            elif k == "designs" and p.maps["designs"][w]["kind"] == "profile":
                yield f"surface {i}: a profile names its surfaces itself"
    shapes = {d: p.shapes(d) for d in ds}
    for i, q in p.maps["requirements"].items():
        for k in ("since", "until"):
            if k in q:
                yield from need(q[k], "designs", f"requirement {i}")
        if ds and "since" not in q:
            yield f"requirement {i}: since which design?"
        if "nominal_mm" in q and q.get("characteristic") == "diameter":
            for s in p.to("constrains", i):
                if shapes.get(q.get("since"), {}).get(s, {}).get("diameter_mm") == q["nominal_mm"]:
                    yield f"requirement {i}: the nominal size is already in the design"
    making = r.get("making", {})
    if making.get("stock", {}).get("kind") == "part":
        yield from need(making["stock"]["design"], "designs", "stock")
    for c in p.maps["choices"].values():
        if "tool" in c:
            yield from need(c["tool"], "tools", "choice")
    for n in making.get("libraries", []):
        yield from file(n, "libraries")
    for i, x in p.maps["runs"].items():
        yield from need(x["piece"], "pieces", f"run {i}")
        yield from need(x["job"], "jobs", f"run {i}")
        if x["job"] in p.jobs:
            path, j = p.jobs[x["job"]]
            if path.startswith("results/"):
                yield f"run {i}: a job that was run belongs in jobs/"
            progs = [q for s in j["setups"] for q in s["programs"] if q["file"] == x["program"]]
            if not progs:
                yield f"run {i}: the job has no program {x['program']}"
            elif "last_step" in x and x["last_step"] not in [s["id"] for s in progs[0].get("steps", [])]:
                yield f"run {i}: the program has no such step"
    for i, x in p.maps["inspections"].items():
        yield from need(x["piece"], "pieces", f"inspection {i}")
        if "after" in x:
            yield from need(x["after"], "runs", f"inspection {i}")
        if "file" in x:
            yield from file(x["file"], f"inspection {i}")
            if "part_frame" not in x:
                yield f"inspection {i}: where does the scan lie on the part?"
        if "part_frame" in x:
            yield from frame_wrong(x["part_frame"])
    for i, x in p.maps["measurements"].items():
        yield from need(x["inspection"], "inspections", f"measurement {i}")
        if not p.to("measures", i):
            yield f"measurement {i}: of what?"
    for path, j, s, prog, st, ls in p.steps():
        for l in ls:
            for x in l.get("finishes", []) + l.get("roughs", []):
                if x not in j.get("surfaces", {}):
                    yield f"{path}: a line cuts a surface the job does not list"
    for path, j in p.jobs.values():
        if j.get("record", r["id"]) != r["id"]:
            yield f"{path}: belongs to another part"
        if "design" in j:
            yield from need(j["design"], "designs", path)
        for s in j["setups"]:
            yield from frame_wrong(s["part_frame"])
            for prog in s["programs"]:
                n = str(Path(path).parent / prog["file"])
                yield from file(n, path)
                text = entries.get(n, b"")
                if (hashlib.sha256(text).hexdigest(), len(text)) != (prog["sha256"], prog["bytes"]):
                    yield f"{n}: not the program that was checked"
                end = text.count(b"\n")
                ids = [x["id"] for x in prog.get("steps", [])]
                last = 0
                for l in prog.get("lines", []):
                    if not last < l["first"] <= l["last"] <= end:
                        yield f"{path}: lines {l['first']} to {l['last']} are out of order or beyond the end"
                    last = l["last"]
                    if "step" in l and l["step"] not in ids:
                        yield f"{path}: lines of a step that does not exist"


def frame_wrong(f):
    z, x = f["z_axis"], f["x_axis"]
    dot = sum(a * b for a, b in zip(z, x))
    if max(abs(math.hypot(*z) - 1), abs(math.hypot(*x) - 1), abs(dot)) > 1e-9:
        yield "a part_frame whose axes are not square unit vectors"


# --- the questions of issue #761 ---------------------------------------------------------


def num(x):
    return f"{x:.4f}".rstrip("0").rstrip(".")


def shape_text(s):
    k = s["kind"]
    if k == "cylinder":
        return f"{'bore ' if s['side'] == 'inner' else ''}Ø{num(s['diameter_mm'])}, z {num(s['z_front_mm'])} to {num(s['z_back_mm'])}"
    if k == "face":
        return f"face at z {num(s['z_mm'])}"
    if ":" in k:
        return f"{k}, which this program does not know"
    f, b = s["front"], s["back"]
    what = f"radius R{num(s['radius_mm'])}" if k == "round" else k
    return f"{what}, Ø{num(f['diameter_mm'])} at z {num(f['z_mm'])} to Ø{num(b['diameter_mm'])} at z {num(b['z_mm'])}"


def tolerance_text(t):
    if "class" in t:
        return t["class"]
    u = "mm" if "lower_mm" in t else "deg"
    return f"{t['lower_' + u]:+g} to {t['upper_' + u]:+g} {u}"


def requirement_text(p, i, q):
    k = q["kind"]
    if k == "size":
        nominal = f" {num(q['nominal_mm'])}" if "nominal_mm" in q else ""
        t = f"{q['characteristic']}{nominal} {tolerance_text(q['tolerance'])}"
    elif k == "thread":
        t = f"thread {q['designation']}"
    elif k == "finish":
        t = f"{q['parameter']} {num(q['max_um'])}"
    elif k == "edge":
        t = f"edge {q['lower_mm']:+g} to {q['upper_mm']:+g} mm"
    elif k == "geometric":
        refs = sorted((l["order"], p.maps["requirements"][l["to"]]["label"]) for l in p.links
                      if l["kind"] == "refers_to" and l["from"] == i)
        t = f"{q['characteristic'].replace('_', ' ')} {num(q['zone_mm'])}" + "".join(
            f" {x}" for _, x in refs)
    elif k == "datum":
        t = f"datum {q['label']}"
    elif k == "purpose":
        t = q["purpose"]
    elif k == "keep":
        t = "stays as it is"
    elif k == "general_tolerance":
        t = f"{q['standard']}-{q['class']}"
    else:
        t = f"{k}, which this program does not know"
    return f"{t} ({q['origin']})" if "origin" in q else t


def measurement_text(p, x):
    ins = p.maps["inspections"][x["inspection"]]
    c = x["characteristic"].replace("_", " ")
    how = f"{ins['instrument']}{', simulated' if ins['origin'] == 'simulated' else ''}"
    if "not_measured" in x:
        return f"{c} not measured: {x['not_measured'].replace('_', ' ')} ({how})"
    if "passed" in x:
        return f"{c} {'passed' if x['passed'] else 'failed'} ({how})"
    u = next(u for u in ("mm", "deg", "um") if f"value_{u}" in x)
    unc = x.get(f"expanded_uncertainty_{u}")
    return f"{c} {num(x['value_' + u])}{f' ± {num(unc)}' if unc is not None else ''} {u} ({how})"


def ask(entries):
    """For every surface of the part: the rows of issue #761, and what is out of date."""
    p = Part(entries)
    now, ds = p.now(), p.designs()
    answers = {}
    for s, shape in now.items():
        own, part = p.wanted(s)
        a = {"is": shape_text(shape), "wanted": [requirement_text(p, i, q) for i, q in own],
             "made_by": [], "expected": [], "measured": [], "check": []}
        a["for_the_whole_part"] = [requirement_text(p, i, q) for i, q in part]
        fam = set(p.family(s))
        if p.stays(s) and not any(q["kind"] not in ("purpose", "datum") for _, q in own):
            a["wanted"].append("stays as it is (the part exists)")
        for path, j, setup, prog, st, ls in p.steps():
            fin = [l for l in ls if fam & set(l.get("finishes", []))]
            rough = [l for l in ls if fam & set(l.get("roughs", []))]
            if not fin and not rough:
                continue
            tool = next((t for t in setup.get("tools", []) if t["number"] == st.get("tool")), None)
            lines = ", ".join(str(l["first"]) if l["first"] == l["last"]
                              else f"{l['first']} to {l['last']}" for l in fin or rough)
            a["made_by"].append(
                f"{'finished' if fin else 'roughed'} by {st['operation'].replace('_', ' ')}"
                + (f" with T{tool['number']}" if tool else "") + f", {prog['file']} line{'s' if re.search('[ ,]', lines) else ''} {lines}")
            cut = {x for l in ls for x in l.get("finishes", []) + l.get("roughs", [])}
            for i in p.out_of_date(st, cut):
                a["check"].append(f"{st['operation'].replace('_', ' ')} is out of date: {p.name(i)} changed or is new")
        for path, j in p.jobs.values():
            for js in (x for i, x in j.get("surfaces", {}).items() if i in fam):
                old = "" if js.get("shape") in (None, shape) else ", for the shape before the change"
                a["expected"] += [f"{e['characteristic']} {num(e['value_mm'])} mm (calculated{old})"
                                  for e in js.get("expected", [])]
        geo = {i for i, q in own if q["kind"] == "geometric"}
        for i, x in p.maps["measurements"].items():
            on = set(p.to("measures", i))
            if on & (fam | geo):
                run = p.maps["runs"].get(p.maps["inspections"][x["inspection"]].get("after"))
                was = run and p.jobs[run["job"]][1].get("surfaces", {}).get(s, {}).get("shape")
                a["measured"].append(measurement_text(p, x) + (
                    ", before the change" if was and was != shape or s not in on and not on & geo else ""))
        state = p.maps["surfaces"][s]
        a["made_by"] = a["made_by"] or ["nothing"]
        a["measured"] = sorted(a["measured"]) or ["nothing"]
        answers[state.get("name", s)] = {k: v for k, v in a.items() if v}
    for s, v in p.maps["surfaces"].items():
        if ds and v.get("seen", {}).get(ds[-1], {}).get("state") == "check":
            answers[v.get("name", s)] = {"check": ["which surface this is now: a person has to say"]}
    return answers


def main(argv):
    if len(argv) > 2 and argv[1] == "check":
        ok = True
        for f in argv[2:]:
            entries = read_entries(f)
            bad = check(entries)
            ok &= not bad
            print(f"{f}: {'good, ' + fingerprint(entries) if not bad else 'refused'}")
            print("".join(f"  {b}\n" for b in bad), end="")
        return 0 if ok else 1
    if len(argv) == 3 and argv[1] == "ask":
        print(json.dumps(ask(read_entries(argv[2])), indent=1, ensure_ascii=False))
        return 0
    if len(argv) == 4 and argv[1] == "pack":
        pack(argv[2], argv[3])
        return 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv))
    except Bad as e:
        sys.exit(f"refused: {e}")
