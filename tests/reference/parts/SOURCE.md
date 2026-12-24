# Real turned parts

`parts.json` names real parts; the files themselves are **not in this repository**.

    python3 scripts/fetch_real_parts.py               # into target/real-parts, SHA-256 checked
    cargo run --release -p intuicam-bench -- real     # runs them, compares with parts.json

| source | parts | files taken from | licence |
| --- | --- | --- | --- |
| `curta` | 36 single parts of the Curta Type I calculator, redrawn from its engineering drawings by the ReCurta project | <https://github.com/BRL-CAD/models>, `ReCurta/` | public domain, as `ReCurta/README.md` there quotes the project |
| `nist` | pin 827-9999-905 of the Design, Manufacturing and Inspection data; PMI test case FTC 11 | the same repository, `NIST/` | public domain, work of the US government (17 U.S.C. § 105) |
| `modulathe` | quill, washer and spacer sleeve of the ModuLathe v2 | linuxcnc-lathe-sim, `models/step/modulathe_v2/` | MIT, © 2024 Maxim Kachurovskiy |
| `intuilathe` | four turned parts of the Intui lathe's turret and tool setter | IntuiLATHE, `mechanics/turret/` | the owner's own |

Each source is pinned to a commit. The Curta and NIST files were chosen by Open CASCADE from
the repository's files: one solid, at least 98 % of its surface turning about one axis, at
least Ø1.5 × 1 mm. Looked at and not used: the ABC dataset (its host is out of reach of the
build machines, and its parts carry their Onshape authors' terms), GrabCAD and Thingiverse
(no redistribution), FreeCAD-library (few turned parts that are not standard hardware).

## What is true of a part

`occt` in `parts.json` is measured by **Open CASCADE** (cadquery-ocp 8.0.1.1), a CAD kernel
IntuiCAM does not use, with `measure_occt.py`:

| check | compared with |
| --- | --- |
| `step-read` | one body, read without a warning |
| `size` | Open CASCADE's largest diameter and length, within 0.01 mm |
| `volume` | Open CASCADE's volume against Pappus's theorem on the section read, within 10⁻⁴ of it or, on small parts, 0.5 µm (the chord error arcs are drawn with) over the surface; a part with flats or cross holes must lie inside its turned section |

The plan, the posted program and the order of work then get the checks of generated parts
(`tests/reference/bench/SOURCE.md`). Parts turned from both ends are checked setup by setup.

## How a part fares

Every part is planned for `intui-lathe` with the `intui-standard` tools in C45, and
`expect` records the outcome today:

- **made**: programmed, every check passes;
- **partly**: the same, but the plan says that something is left (no drill of that size, a
  bar too large to part off);
- **refused**: a message and no program;
- **failed**: a check fails. This is a gap of ours, and `why` names its issue.

`failing` lists the failed checks. `order-changes` is listed too, but unneeded tool changes
cost time, not the part, so they do not change the outcome. The comparison is a ratchet: a
part that fares worse fails the run, and so does one that fares better until `expect` says so.

The outcomes are predictions of the simulation. None of these parts has been cut.
