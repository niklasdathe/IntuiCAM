# Reference data

Every file here comes from an outside authority (see CLAUDE.md, rule 1). Each entry
records where it came from and its licence.

## `linuxcnc/g71_stepped_shaft.ngc`, `linuxcnc/g71_stepped_shaft.canon`

- **What:** a G71 roughing cycle on a stepped shaft (Ø20 × 20, Ø26 × 20 from a Ø32
  bar; D 0.2, I 2, R 0.5) and the canonical machine commands LinuxCNC's interpreter
  produces for it.
- **Source:** the `.ngc` program was written for IntuiCAM (MIT OR Apache-2.0). The
  `.canon` file is the output of LinuxCNC's standalone interpreter `rs274 -g`,
  LinuxCNC 2.10.0~pre2, commit `f6d2c4efbe7be7a5d8fd3aef4f9cd42fc2ee022f`
  (https://github.com/LinuxCNC/linuxcnc), with the sequence-number columns removed.
- **Licence:** LinuxCNC is GPL-2.0; this file is program *output* (machine commands
  for our input), not LinuxCNC code. No LinuxCNC code is used by IntuiCAM.
- **Note:** LinuxCNC's G71 emits no cuts under `G95` (feed per revolution) in this
  version, so the program uses `G94`; only the geometry is compared.
- **Regenerate:** `rs274 -g g71_stepped_shaft.ngc | awk '{$1="";$2=""; sub(/^  /,""); print}'`
  (see `docs/references.md` for building `rs274`).

## `linuxcnc/g76_*.ngc`, `linuxcnc/g76_*.canon`

- **What:** three G76 threading cycles in diameter mode (`G7`) and the canonical machine
  commands LinuxCNC's interpreter produces for them: `g76_external_m20` (M20×2.5-6g
  external, R 2, Q 29.5, H 1), `g76_internal_m24` (M24×1.5-6H internal, R 1.5, Q 29.5,
  H 2), `g76_external_m10_radial` (M10×1.5-6g external, R 1, Q 0, H 0).
- **Source:** the `.ngc` programs were written for IntuiCAM (MIT OR Apache-2.0); their
  words are the thread's crest, depth (ISO 68-1 / DIN 13-1) and the cycle's settings. The
  `.canon` files are the output of LinuxCNC's standalone interpreter `rs274 -g`, LinuxCNC
  commit `f6d2c4efbe7be7a5d8fd3aef4f9cd42fc2ee022f`, with the sequence-number columns
  removed.
- **Licence:** as above: program output for our input, no LinuxCNC code.
- **Regenerate:** `rs274 -g g76_external_m20.ngc | awk '{$1="";$2=""; sub(/^  /,""); print}'`
  (likewise for the others).

## `step/collar_shaft_fits_occt.step`, `step/write_fits.py`

- **What:** the collar shaft (`assets/models/collar_shaft.step`) as an AP242 file with
  semantic PMI: a diameter dimension with the ISO 286 class h6 on each of the two
  cylindrical faces of its Ø20 shaft, and one with H7 on its Ø12 bore
  (`dimensional_size` 'diameter', `limits_and_fits`, `plus_minus_tolerance`).
- **Source:** written by Open CASCADE 8.0's STEP translator (`STEPCAFControl_Writer`
  with GD&T, through the `cadquery-ocp` 8.0.1.1 Python binding from PyPI) with
  `write_fits.py`, which was written for IntuiCAM:
  `python write_fits.py assets/models/collar_shaft.step collar_shaft_fits_occt.step 20:h6 12:H7`.
- **Licence:** Open CASCADE is LGPL-2.1 with an exception; this file is its *output*
  for our input (MIT OR Apache-2.0). No Open CASCADE code is used by IntuiCAM.
- **Note:** Open CASCADE's writer puts `(enum value + 1)` into `limits_and_fits.grade`,
  two above the IT number (IT6 is written as `'8'`;
  `STEPCAFControl_GDTProperty::GetLimitsAndFits`, OCCT 7.8 and master), while its
  reader (`GetDimClassOfTolerance`) and NIST's STEP File Analyzer and Viewer
  (`sfa-dimtol.tcl`) take the grade as the IT number. The script passes the grade
  two below, so the file holds `'6'` and `'7'` as the CAx-IF practice means.
- **Cross-check (not in the repository):** an AP242 file written by Open CASCADE 7.8
  in a CERN-OHL-S project gives a Ø8 bore both `LIMITS_AND_FITS('H','hole','8','')`
  and explicit limits 0/+0.022 mm, which is H8 by ISO 286-2 Table 6: the grade is the
  IT number.

## `machines/haas_desktop_lathe_occt.json`

- **What:** volume, area, centroid and box (mm) of each of the 21 solids of Haas's
  Desktop Lathe model, as Open CASCADE reads them: the reference for IntuiCAM's own
  STEP reader on the same file (`crates/intuicam-io/tests/machines.rs`).
- **Source:** the model is Haas Automation's `desktop_lathe_solid_models_08_2024.STEP`
  (`10000261263 Desktop lathe Master Assembly`, SolidWorks 2022, AP203, 2024-04-19),
  published by Haas for CAM simulation and supplied by the project owner. The values
  were computed by Open CASCADE 7.8 (OCP 8.0.1.1, `STEPControl_Reader`,
  `BRepGProp`, and for the box `BRepExtrema_DistShapeShape` to planes beyond each side:
  `BRepBndLib::AddOptimal` stood up to 7.4 µm off two solids' B-spline faces), run
  offline; Open CASCADE is not a dependency of any IntuiCAM crate.
- **Licence:** the model is Haas's and is **not** in the repository; these are
  measurements of it. Set `INTUICAM_HAAS_STEP` to the file to run the test.
- **Measured from it** (also by Open CASCADE): spindle axis along the model's `x`,
  centre at `(y, z) = (23.957, 96.612)`; chuck body Ø66.55; three jaws closed to
  Ø10.0, their tips at `x = 10.1`; a Ø99.6 drum turret whose axis is parallel to the
  spindle at the same height, 96.67 mm from it at home. Haas's model notes put the
  origin where the X and Z ball screws cross, with the turret at home.
- **Chuck outline** (`machines/haas_chuck_envelope.py`, Open CASCADE): the radial
  projection of the chuck body and the jaws about the spindle axis, over 0.25 mm bins
  along it, from triangle edges sampled every 0.05 mm (a distance to the axis is
  largest on a slice's boundary). Jaws: gripping face at r 5.009 over their whole
  25.55 mm; stepped 15.062 (front 4.8 mm), 23.000 (to 9.8 mm), 30.014 (the base, into
  the body's slots). Body: r 33.276 from 14.0 to 37 mm behind the jaw tips, r 14.874
  behind it to 47.1 mm. `MachineProfile::haas_desktop_lathe` holds these stepped out
  to the bins' edges.
- **Regenerate:** `python machines/occ_solids.py desktop_lathe_solid_models_08_2024.STEP`
  (and `machines/haas_chuck_envelope.py` the same way) with OCP installed
  (`pip install cadquery-ocp`), outside the build.

## `machines/modulathe_v2/*.step`, `*_occt.json`, `LICENSE`

- **What:** two parts of ModuLathe v2, the tool-holder block `Toolpost60Simple.step`
  and the spindle front `Head-SpindleFront.step`, and Open CASCADE's volume, area,
  centroid and box of each solid in them.
- **Source:** `https://github.com/kachurovskiy/modulathe`, `v2/step/`, commit
  `12fb197bc0caeaf15062fc1c5869d2be6af981cf` (files written by FreeCAD with Open
  CASCADE's STEP processor 7.8). The values were computed as for the Haas model.
- **Licence:** MIT, Copyright (c) 2024 Maxim Kachurovskiy; the licence text is in
  `machines/modulathe_v2/LICENSE`.
- **Also measured** from the FreeCAD assembly `v2/freecad/Assembly.FCStd` (Open
  CASCADE reading the parts' BRep, placed by the assembly's links; not in the
  repository): spindle centre at `(x, y) = (0, 15)`, tailstock towards `-z` (so ISO
  841 `+Z` is the assembly's `-z`); the spindle bore opens at Ø44.40, the MT5
  large-end diameter of DIN 228-1 (44.399 mm), and narrows to Ø38.5, the README's
  38 mm through hole; the tool block is a 60 mm cube holding one tool.

## `tooling/paulimot_holders_photo.json`, `tooling/paulimot_photo.py`

Plan-view silhouettes of the five indexable turning holders of the Paulimot set 2133
(SCLCR1212-06, SCLCL1212-06, SDJCR1212-07, SDNCN1212-07, SSSCR1215H09), measured by
`paulimot_photo.py` on the seller's product photo of the set (first gallery image of the
product page on paulimot.de, retrieved 2026). The photo itself is the seller's and is not
in this repository; only the measured numbers are. Scale: 6.75 px/mm across, from the
12 mm shanks; along, the photo's lengths scaled so that SSSCR1215H09 measures
l1 = 100 mm (ISO 5608:2012 Table 6, letter H). The product page's technical data agrees:
shank cross-sections 12 × 12, 12 × 15 and 13 × 12 mm, overall lengths 100, 102 and
110 mm (SWUCR1012J06: J = 110 in Table 6). Accuracy about ±0.5 mm, calibrated on the
DCMT 070204 insert, whose width is known from ISO 1832 in closed form: the photo shows it
up to 0.45 mm wider per side. Used by `crates/intuicam-tooling/tests/paulimot_photo.rs`.

## Sandvik Coromant, "Tips for step and chamfer drilling" (quoted, no file)

- **What:** the rule behind the order of drills in a stepped bore
  (`crates/intuicam-cam/tests/stepped_bore.rs`, `plan.rs`). No file is stored.
- **Source:** https://www.sandvik.coromant.com/en-gb/knowledge/drilling/step-drilling-and-chamfer-drilling,
  retrieved 2026-12-11, section "How to apply": "Stepped holes by drilling two holes: First
  larger diameter, then smaller. Always start drilling the large diameter to assure centering
  of drill point and avoid chipping of cutting edges. When drilling the small diameter make
  sure that the drill point angle is equal to or smaller than the large drill to ensure that
  the point hits the workpiece first." and "Stepped holes by drilling and boring: Start with
  drilling then boring."
- **Licence:** third-party page; only these sentences are quoted. The page and its saved
  copy are not committed.
- **Note:** the tips are given for solid carbide drills; they are applied here to DIN 1897
  HSS twist drills.

## `step/occt_section.py`, `step/*_section_occt.json`, `step/fillet_head_occt.step`, `step/write_fillet.py`

- **What:** independent Open CASCADE meridian sections for `intuicam_geom::exact::exact_section`.
  `collar_shaft_section_occt.json` (12 line edges) and `fillet_head_section_occt.json`
  (3 lines and the R2 torus arc as a `circle`) hold every edge of the STEP solid cut by a
  half-plane through its axis, as `(z, r)` endpoints plus centre and radius for circles; the axis
  is recorded in each file (origin 0, direction +z). `fillet_head_occt.step` is a Ø20 x 20 mm
  cylinder with a convex R2 front fillet (Ø16 flat face at z = 0), built with
  `BRepPrimAPI_MakeRevol` by `write_fillet.py` and written with `STEPControl_Writer` (AP214).
- **Source:** Open CASCADE 8.0 through `cadquery-ocp` 8.0.1.1 (PyPI), with the two scripts
  written for IntuiCAM: `python occt_section.py <name>.step <name>_section_occt.json` on
  `collar_shaft_fits_occt.step` and `fillet_head_occt.step`; the section uses `BRepAlgoAPI_Section`
  with a bounded half-plane face turned 0.37 rad off the seam lines.
- **Licence:** Open CASCADE is LGPL-2.1 with an exception; these files are its *output* for our
  input (MIT OR Apache-2.0). No Open CASCADE code is used by IntuiCAM; offline reference only.
