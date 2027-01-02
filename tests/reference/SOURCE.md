# Reference data

Every file here comes from an outside authority (see CLAUDE.md, rule 1). Each entry
records where it came from and its licence.

## `linuxcnc/g71_stepped_shaft.ngc`, `linuxcnc/g71_stepped_shaft.canon`

- **What:** a G71 roughing cycle on a stepped shaft (Ø20 × 20, Ø26 × 20 from a Ø32
  bar; D 0.2, I 2, R 0.5) and the canonical machine commands LinuxCNC's interpreter
  produces for it.
- **Source:** the `.ngc` program was written for IntuiCAM (proprietary, see `LICENSE`). The
  `.canon` file is the output of LinuxCNC's standalone interpreter `rs274 -g`,
  LinuxCNC 2.10.0~pre2, commit `f6d2c4efbe7be7a5d8fd3aef4f9cd42fc2ee022f`
  (https://github.com/LinuxCNC/linuxcnc), with the sequence-number columns removed.
- **Licence:** LinuxCNC is GPL-2.0; this file is program *output* (machine commands
  for our input), not LinuxCNC code. No LinuxCNC code is used by IntuiCAM.
- **Note:** LinuxCNC's G71 emits no cuts under `G95` (feed per revolution) in this
  version, so the program uses `G94`; only the geometry is compared.
- **Regenerate:** `rs274 -g g71_stepped_shaft.ngc | awk '{$1="";$2=""; sub(/^  /,""); print}'`
  (see `docs/references.md` for building `rs274`).

## `linuxcnc/g72_stepped_disc.ngc`, `linuxcnc/g72_stepped_disc.canon`

- **What:** a G72 facing roughing cycle on a stepped disc (Ø24 × 4 hub, Ø50 × 6 flange
  from a Ø64 bar; D 0.2, I 1, R 0.5) and the canonical machine commands LinuxCNC's
  interpreter produces for it. The profile runs with X falling, as G72 requires.
- **Source:** the `.ngc` program was written for IntuiCAM (proprietary, see `LICENSE`). The
  `.canon` file is the output of LinuxCNC's standalone interpreter `rs274 -g`, LinuxCNC
  commit `f6d2c4efbe7be7a5d8fd3aef4f9cd42fc2ee022f` (the CI build), with the
  sequence-number columns removed. The same build reproduces `g71_stepped_shaft.canon`
  line for line.
- **Licence:** as above: program output for our input, no LinuxCNC code.
- **Note:** `G94`, as for G71; only the geometry is compared.
- **Regenerate:** `rs274 -g g72_stepped_disc.ngc | awk '{$1="";$2=""; sub(/^  /,""); print}'`

## `linuxcnc/g76_*.ngc`, `linuxcnc/g76_*.canon`

- **What:** three G76 threading cycles in diameter mode (`G7`) and the canonical machine
  commands LinuxCNC's interpreter produces for them: `g76_external_m20` (M20×2.5-6g
  external, R 2, Q 29.5, H 1), `g76_internal_m24` (M24×1.5-6H internal, R 1.5, Q 29.5,
  H 2), `g76_external_m10_radial` (M10×1.5-6g external, R 1, Q 0, H 0).
- **Source:** the `.ngc` programs were written for IntuiCAM (proprietary, see `LICENSE`); their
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
  for our input (proprietary, see `LICENSE`). No Open CASCADE code is used by IntuiCAM.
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

## `step/collar_shaft_gdt_occt.step`, `step/write_gdt.py`

- **What:** the collar shaft (`assets/models/collar_shaft.step`) as an AP242 file with seven
  geometrical tolerances and datum A (the Ø30 cylinder) as semantic PMI.
- **Source:** Open CASCADE 8.0's STEP translator (as `collar_shaft_fits_occt.step`), with
  `write_gdt.py`, written for IntuiCAM:
  `python write_gdt.py assets/models/collar_shaft.step collar_shaft_gdt_occt.step`.
- **Licence:** output of Open CASCADE for our input (proprietary, see `LICENSE`).
- **Note:** Open CASCADE writes the values in millimetres with the unit metre, and reads its
  own file back 1000 times too large. The script corrects the unit in the file.

## `step/collar_shaft_gdt_solidcraft.step`, `step/solidcraft_gdt.json`

- **What:** the same part with five of these tolerances and datum A, as SolidCraft writes them.
- **Source:** SolidCraft CLI 0.68.0 (https://github.com/tangency-labs/solidcraft, release
  binary), which ran the commands in `solidcraft_gdt.json`, written for IntuiCAM. It refuses
  a coaxiality on a face without a diameter dimension, so the two coaxialities are missing.
- **Licence:** output of SolidCraft for our input (proprietary, see `LICENSE`).

## NIST MBE PMI STEP files (not in the repository)

- **Source:** NIST, "NIST PMI STEP files",
  <https://www.nist.gov/document/nist-pmi-step-files> (linked from "Download Free CAD
  Models, STEP Files, and Test Results", MBE PMI Validation and Conformance Testing).
  AP203/AP242 files of the CTC, FTC and STC test models, with NIST's PDF drawings.
- **Use:** CI downloads the zip and sets `INTUICAM_NIST_PMI_DIR`
  (`crates/intuicam-io/tests/nist_pmi.rs`); the expected values are read off NIST's
  drawing of the same part (`nist_ftc_10_asme1_rb.pdf`, view C: three holes Ø3.5 G6).
- **Why not committed:** they are NIST's files (about 14 MB zipped); like the Haas model,
  third-party models stay out of the repository.
- **Note:** NIST's README says the files are not error-free reference files; the two
  test case 10 files write the class differently (`'G6'` whole in FTC 10, `'G'` + `'6'`
  in STC 10).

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
- **Chuck** (`MachineProfile::modulathe_chuck_body` / `modulathe_chuck_jaw`): the
  README's "Sanou 125mm" chuck, taken as the K11-type Ø125 three-jaw chuck of Hare &
  Forbes Machineryhouse, product sheet code C202
  (`https://the.machineryhouse.com.au/print?code=c202`): D1 95 (spigot), D2 108 (bolt
  circle, 3 x M8), D3 30 (through bore), H 84 (overall height with jaws), H1 58 (body
  height), h 4, maximum speed 3000 rpm, clamping 2.5-40 mm with outside jaws and
  38-110 mm reversed. Only these numbers are transcribed (no sheet text or image is
  committed). Cross-checked against `v2/freecad/Spindle125-50-45.FCStd` (same commit,
  measured with Open CASCADE): spindle flange Ø125 x 12.2 with bolt slots at r 49.9-58.1
  (bolt circle r 54 = D2/2), a Ø95 pilot 3 mm long (= D1), MT5 bore Ø44.4 narrowing to
  Ø38.5. That the README's "Sanou" chuck is the C202 chuck is an assumption:
  **unverified**.
- **Unverified:** the jaw's radial step heights (r 8 / 16 / 24 over the 26 mm it stands
  proud, base running back to z = -50) are a placeholder, not published; replace them
  with values measured on the owner's jaws. The body is modelled as a plain Ø125
  cylinder (the spigot, bolt circle and bore are not in the outline). Spindle speed
  (2000 rpm), rapid and feed rates, and the Z stroke of 400 mm (rails 600 mm less a
  160 mm carriage gives at most 440 mm) are **unverified**.

## `machines/modulathe_v2/full_assembly_occt.py`, `full_assembly_occt.json`, `M12Washer.step`

- **What:** the complete ModuLathe v2 (75 visible parts of `Assembly.FCStd`: rails, bearing
  blocks, ballscrews and nuts, motors, mounts, couplers, bearings, brackets, handwheels,
  covers, cabinet, encoder, belt and pulleys, tailstock, toolpost, tool ...). The script
  resolves every `App::Link` to its external FCStd file and PartDesign body, takes the body's
  Tip shape (`<Body>.Shape.brp`), undoes the body's own `Placement`, writes one AP242 STEP per
  unique part (60 files, ~16 MB, written to the lathe-sim repository, not committed here)
  and `full_assembly_occt.json`: per instance the part file, label, 4x4 matrix part -> ISO 841
  (`(x, y, z) -> (x, 15 - y, -115.5 - z)` after the link `Placement`), kinematic group and
  Open CASCADE's volume, centroid and box of the placed solid. `M12Washer.step` (9 KB) is
  one part kept as a fixture for the always-on test.
- **Source:** `github.com/kachurovskiy/modulathe`, `v2/freecad/*.FCStd`, commit
  `12fb197bc0caeaf15062fc1c5869d2be6af981cf`, MIT (`modulathe_v2/LICENSE`).
- **Not resolved / not inherited:** two links have `Visibility = false` and are not
  instanced (`BK10Axial`, `TailstockCover`); `BallNut1204` has the document origin as its
  placement upstream (never mounted); `missing_parts_occt.py` mounts it (below); the upstream has
  no chuck (the native chuck of `machine_model` is added). Groups were assigned from the
  positions and the upstream structure (static, spindle, carriage_z, cross_slide_x,
  tailstock); the bearings, motor pulley, encoder gear and belt rotate with their own shaft
  speeds and are listed `static`.
- **Kernel workarounds:** the solidcore reader refuses two parts as OCCT writes them:
  `Spindle125-50-45` (spline edges on cylinders: the fitted pcurves exceed the volume-sign
  work budget; written without pcurves, re-exported after reading OCCT's own export back) and `Motor1100w` (a hyperbola edge on a cone whose
  given pcurve is shorter than the edge; written as NURBS, volume +0.15 %). The manifest
  keeps OCCT's values of the original shape.
- **Regenerate:** `python -I full_assembly_occt.py <dir with the FCStd files> <parts dir>
  full_assembly_occt.json` (OCP, outside the build). The tool-tip reference and tests are
  in `intuicam_io::machine_model::full`.

## `machines/modulathe_v2/missing_parts_occt.py` (32 more instances in `full_assembly_occt.json`)

- **What:** the parts the upstream `Assembly.FCStd` does not link, each instance with an
  `origin` (`kind`, `what`, `source`, `license`, `placement`). Audit of upstream 12fb197: all
  41 part files are used by the assembly; left out are the bodies inside them that it does
  not link and the off-the-shelf parts nobody modelled.
  - `upstream-body` (MIT, placed by the sibling rule: the bodies of one FCStd share its
    frame; checked on the two spindle bearings `Head.FCStd` also holds, which land on the
    assembly's bearing links to 0.01 mm): the 5" display NX8048P050 and the ESP32-WROOM-1 in
    the controller case (`H5Mount`), the two handwheel encoders (`Handwheels`), the 48 V and
    5 V power supplies (`Cabinet` bodies `Block48`, `Block5`) and the cabinet lid, the
    spindle-lock holder (`Head` `StopHolder`).
  - `upstream-part` (MIT): the X stepper, the same NEMA23-100 as Z, on HM10-57's motor face
    (x −190.6, pilot in its Ø38.1 bore on the X screw axis; the README says "NEMA23
    motors", the X motor's length is assumed equal to Z's); three more M12 nut and washer
    pairs on the head and four under the bed (README: "use 4 M12 threaded rods with washers
    and nuts to attach the head"; head and bed have the four through holes).
    `BallNut1204` is mounted in `BallNutMount2M5` (its flange holes on r 16 match the
    mount's tapped holes on r 16, the flats span the mount's 30 mm height).
  - `generated` (MIT OR Apache-2.0, OCCT primitives): four M12 threaded rods (DIN 976-1,
    nominal Ø12 per ISO 261, thread not modelled, length 342.6 from 1.5 mm past each nut);
    the 9 mm GT3 spindle belt (Gates PowerGrip GT3 section: PLD 0.381, thickness 2.41, tooth
    height 1.14; a toothless band between the pulley outside diameters and the belt back,
    on the upstream pulley and gear centres, between the motor pulley's flanges); the
    tailstock quill (Ø27 in the upstream Ø27.12 bore, 10 mm out, length estimated), MT2
    revolving centre (ISO 296 / DIN 228-1: gauge Ø17.780, taper 1:20.020, 75 mm; ISO 298
    60° point; body estimated) and handwheel (estimated: the vendor drawing of the
    "MT2 tailstock 100mm, Type B" was not reachable); a turning tool SDJCR 2020K11 with
    DCMT 11T304 (ISO 5608 h = b = 20, l1 = 125, κr 93°; ISO 1832 55°, IC 9.525, s 3.97,
    rε 0.4; `f` 25 and the head length are `HolderBody::from_code`'s unverified values) on
    Toolpost60's top beside the parting blade, where a 20 mm shank puts the cutting edge
    on the axis (ISO 5608 §3.6.1).
- **Left out:** casting molds, mold cores and the rebar spider (cast inside the concrete
  head, entirely within its solid), the bearing pusher and depth spacer (install aids),
  `Toolpost60Simple` and `BK12Axial` (alternatives), `TailstockCover` and
  `HandwheelsMount`/`Pulse2` (hidden upstream), the drill mask of `BallNutMount2M5`, the
  `Head` `Plate` (not in the upstream assembly; it would lift the upstream M12 nut), the
  `M12x300` cap screw (the README uses threaded rods), the two T-track clamp handles (the
  plate's free Ø8 holes over the tracks lie under the tailstock base: no place for them in
  the upstream model).
- **Clashes found:** the upstream washer sits 0.25 mm into the head top; its copies
  inherit that. The X ball nut meets the MiddlePlate land by 4 mm at the model pose
  (upstream placement of the nut mount; the nut and the plate do not move against each
  other, so the twin does not see it).
- **Kinematic groups and the toolpost (issue #260):** the bolt holes decide them. BF10 and
  HM10-57 sit on the TopPlate's tapped holes (x 140 and −116.5, z −22.5 / 23.5) and the
  nut mount's two counterbored M5 holes on the MiddlePlate's, so the X screw, its supports
  and the X motor move with the cross slide and the nut and its mount with the carriage
  (they had been the other way round, which ran the mount through the MiddlePlate land
  over most of the travel). Turning the MiddlePlate round instead takes all of the
  mount's holes off the plate's. The cross slide's stroke between its hard stops (HM10-57
  at the end of its MiddlePlate pocket, the short guard on the HGW15CC blocks) is then
  122 mm (README: 136 mm); at the upstream toolpost position the tool tip would only
  reach X −85…37, so `Toolpost60` and its blade are bolted 40 mm further along +X on the
  TopPlate's M8 grid (a documented deviation, `deviation` in the manifest): X −45…77.
- **Regenerate:** `python -I missing_parts_occt.py <dir with the FCStd files> <parts dir>
  full_assembly_occt.json` after `full_assembly_occt.py` (idempotent).
- **Checks:** `modulathe_full.rs` `added_parts_match_closed_forms_and_standards` (rod and
  live-centre volumes by closed form from ISO 261 / ISO 296 / ISO 298, motor and nut on
  the X screw axis); with the part files, every added instance read by the kernel within
  1 % of OCCT's volume and box.

## `machines/modulathe_v2/assembly_occt.json`, `assembly_occt.py`, `chuck125_vevor_occt.json`

- **What:** Open CASCADE's volume, area, centroid and box of the ModuLathe v2 parts that
  the native B-rep machine model (`intuicam_io::machine_model`, `intuicam machine-model`)
  stands for, in the FreeCAD assembly's frame: `Head`, `Bed780`, `MiddlePlate` (carriage),
  `TopPlate` (cross slide), `Toolpost60`, `Spindle125_50_45`, `TailstockPlate`,
  `Tailstock100`; the spindle's axial section (file `x` along the axis, front at 0) and
  the head's section through `x = 0`. `chuck125_vevor_occt.json` holds the solids of the
  owner's VEVOR 125 mm chuck STEP (`klauw 125 vevor v4.step`: body, three jaws, three
  screws; the file is third-party and not in the repository, tests read it from
  `INTUICAM_CHUCK125_STEP`), measured as for the Haas model (`occ_solids.py`).
- **Source:** `github.com/kachurovskiy/modulathe`, `v2/freecad/*.FCStd`, commit
  `12fb197bc0caeaf15062fc1c5869d2be6af981cf` (MIT, `modulathe_v2/LICENSE`); the FCStd
  files are not in the repository. A link shows its body's shape moved by the link's
  `Placement`; the body's own `Placement` (non-identity for MiddlePlate, TopPlate and
  Toolpost60) is first undone. The assembly solver leaves up to 1e-4 mm of noise in
  the placements (TopPlate y = -85.0001).
- **Regenerate:** `python assembly_occt.py <dir with the FCStd files> > assembly_occt.json`
  (OCP, `pip install cadquery-ocp`, outside the build).
- **Frame:** the assembly has the spindle axis along its `z` through `(x, y) = (0, 15)`,
  the tailstock towards `-z` and the bed below (`-y`). The model uses the proper rotation
  `(x, y, z) -> (x, 15 - y, -115.5 - z)` into the ISO 841 machine-part frame, so `+Z` is
  towards the tailstock, `+X` towards the cross slide, `z = 0` on the jaw front face:
  spindle flange front (assembly `z = -32.2`) = chuck body back (`z = -83.3`), 57.3 mm
  deep body, 26.0 mm proud jaws; the head's front face and the spindle's r 30 shoulder
  are at `z = -115.5` (assembly `z = 0`), which agrees with the upstream assembly
  independently of the chuck.
- **Native solids (envelopes, volume at or above Open CASCADE's):**
  - chuck body: revolve of Ø125 x 57.3 with the Ø30 bore and three 16 mm jaw slots (floor
    at the jaws' back face, 19 mm deep): 618 830.4 mm^3 against OCCT's 612 757.5 (+0.99 %,
    the outer groove, bolt holes and edge breaks left filled); jaws: prisms of
    `modulathe_chuck_jaw()` x 16 mm, 32 342.4 mm^3 against OCCT's 27 817.1 (+16.3 %: no
    serrations, screw pockets);
  - spindle: revolve of the OCCT section without the Ø95 x 3 pilot (it sits in the chuck's
    own recess, C202 D1 95 / h 4; the VEVOR body's back face is flat) and with the
    flange's bolt slots filled: 240 154.0 mm^3; with the pilot 256 788.0, +1.97 % over
    OCCT's 251 838.6;
  - head, bed, carriage, cross slide, tool block, tailstock plate and body: OCCT boxes of
    the placed parts (volumes 84 to 99 % of the boxes'); the head has the r 26 bore (its
    smallest cavity radius in the section `x = 0`).
  - The exported STEP read by Open CASCADE (OCP) gives the same 12 solids with the same
    volumes and boxes.
- **Unverified:** the tool's overhang from the tool block (20 mm, `MachineAssembly`'s
  convention) and with it the slide pose at which the model stands (`model_pose`: x = -30,
  z = -49.5; the upstream assembly's slides are at an arbitrary position, where the tool
  block overlaps the chuck's envelope); the tailstock's position (it slides along the bed)
  and its quill and live centre (not among the upstream parts); the head's bore at other
  angles than the section `x = 0`; rails and bearing blocks (30 mm between bed top and
  carriage) are not modelled; that the Sanou chuck is the VEVOR/C202 chuck (see above).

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

## Caliper measurements of the Paulimot holders (`assets/tools/solidcraft/measurements/`)

The owner's own caliper and depth-gauge readings of the real Paulimot set 2133 tools,
taken on 2026-12-12 (SCLCR1212-06, SCLCL1212-06, QA1212R-03 so far), one JSON file per
tool in the SolidCraft models' parameter names (see that folder's README). They are the
owner's work, under the repository's licence. They replace the photo silhouettes above
for those holders: `ToolLibrary::paulimot_12mm` builds their collision plans from them
(`intuicam_tooling::solidcraft::measured_body`, #277), checked by
`measured_bodies_reproduce_the_caliper_values`; the photo test no longer judges them.
Readings to about ±0.05 mm; heights and lengths the owner could not take are marked as
photo estimates in the thread of #275, and only the plan (top view) enters the CAM.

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

## `step/round_grooves_occt.step`, `step/write_round_grooves.py`

- **What:** a Ø20 x 44 mm knob with arcs of 150°, 180° and 240°: a ball R6 on a neck, a
  half-round groove R2 and one narrower at its mouth than inside. The expected arcs are the
  closed-form ones in the script.
- **Source:** Open CASCADE 8.0 through `cadquery-ocp` 8.0.1.1 (PyPI), with the script written
  for IntuiCAM: `python write_round_grooves.py round_grooves_occt.step`.
- **Licence:** output of Open CASCADE (LGPL-2.1 with an exception) for our input. No Open
  CASCADE code is used by IntuiCAM.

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
  input (proprietary, see `LICENSE`). No Open CASCADE code is used by IntuiCAM; offline reference only.


## `step/write_bodies.py`, `step/collar_shaft_bodies_fits_occt.step`

- **What:** `collar_shaft_fits_occt.step` cut by the planes z = −12 (through the Ø20 cylinder
  and the drill-point cone) and z = −30 (the Ø20/Ø30 shoulder) into three touching solids,
  written as one compound with ISO 286 classes on its faces (Ø20 h6 on each of the three
  Ø20 cylindrical faces, Ø12 H7 on the bore): a part of several bodies.
- **Source:** Open CASCADE 8.0 through `cadquery-ocp` 8.0.1.1 (PyPI): `python write_bodies.py`
  (`BRepAlgoAPI_Common` with boxes, XDE GD&T, `STEPCAFControl_Writer`, AP242). The three
  solids' Open CASCADE volume, 29071.737 mm³, equals the closed-form volume of the
  collar-shaft drawing.
- **Licence:** Open CASCADE *output* for our input (proprietary, see `LICENSE`).

## `step/write_revolved.py`, `step/{spline_knob,poly_spline,nurbs_ellipse}_occt.step` and their `*_section_occt.json`

- **What:** three turned parts whose curved face is a `SURFACE_OF_REVOLUTION` of a B-spline:
  a cubic B-spline shoulder (`spline_knob`), a degree-1 B-spline outline of a cylinder, a cone
  and a cylinder as one edge (`poly_spline`) and a quarter ellipse as a rational B-spline
  (`nurbs_ellipse`); drawings in the script's header. The JSON files are their Open CASCADE
  sections by `occt_section.py` (which now also writes 201 Open CASCADE points on each
  B-spline section edge and the solid's volume from `BRepGProp`).
- **Source:** Open CASCADE 8.0 through `cadquery-ocp` 8.0.1.1 (PyPI): `python write_revolved.py`
  (`BRepPrimAPI_MakeRevol`, `GeomAPI_PointsToBSpline`, `GeomConvert`, `STEPControl_Writer`,
  AP214), then `python occt_section.py <name>_occt.step <name>_section_occt.json`.
- **Licence:** as above: Open CASCADE *output* for our input (proprietary, see `LICENSE`).

## `drawing/write_sleeve.py`, `drawing/hlr_occt.py`, `drawing/grooved_sleeve_occt.step`, `drawing/*_hlr_occt.json`

- **What:** views of three turned parts by Open CASCADE's hidden-line removal, the reference for
  `intuicam-drawing`: from outside (visible and hidden lines), and without the quarter in front of
  and under the axis, which is a half section. `grooved_sleeve_occt.step` is a part made for it,
  with a stepped bore and a recess, a groove in its face, a round groove, a fillet, a roundover
  and a cone; its section is in the script. The others are `step/collar_shaft_fits_occt.step`
  and `step/fillet_head_occt.step`. Points `[z, x]` in mm; arcs as 129 points.
- **Source:** Open CASCADE 8.0 through `cadquery-ocp` 8.0.1.1 (PyPI):
  `python write_sleeve.py grooved_sleeve_occt.step`, then
  `python hlr_occt.py <name>_occt.step <name>_hlr_occt.json` (`HLRBRep_Algo`, `BRepAlgoAPI_Cut`).
- **Licence:** as above: Open CASCADE *output* for our input (proprietary, see `LICENSE`).

## `linuxcnc/vismach/modulathe_v2_poses.json`

- **What:** where LinuxCNC's Vismach puts the ModuLathe v2 tool tip and three box corners
  of one part per kinematic group (`Head`, `TailstockPlate`, `ShaftKey4x4`, `MiddlePlate`,
  `Toolpost60`, `TopPlate`), in the LinuxCNC machine frame, at 20 poses over the soft-limit
  grid (X −5…131, Z −385…15, assorted spindle angles) and at 25 evenly spaced rows of the
  recorded run `01_facing_and_od_turn_g64p0.001.trace.csv.gz`. Each trace pose keeps its CSV
  row. The reference of the closed-loop C1 gate (`crates/intuicam-io/tests/vismach_twin.rs`).
- **Source:** `runner/vismach_poses.py` of `niklasdathe/linuxcnc-lathe-sim` (sim PR 17 merged as acc8960; the TopPlate markers re-recorded 40 mm towards −X after issue #260 moved the toolpost, every other value bit-identical;
  the tool tip in the toolpost's chuck-side face, issue #234; first recorded at 152f4a3) running LinuxCNC's own `lib/python/vismach.py` at
  commit `f6d2c4efbe7be7a5d8fd3aef4f9cd42fc2ee022f` (sha256 `41b883b4…59d2d3c`) on the sim's
  `vismach/modulathe_v2_gui.py` scene, Mesa llvmpipe 25.2.8 under Xvfb, 2026-12-12.
- **Licence:** LinuxCNC is GPL-2.0; this file is program *output* for our input, not
  LinuxCNC code. The scene and the meshes are proprietary (IntuiCAM) / MIT (ModuLathe).
- **Precision:** Vismach's matrix stack is single precision; the spindle angle (about
  200 revolutions in the trace rows) is rounded to a float, which moves the `ShaftKey4x4`
  corners by up to 2 µm.
- **Regenerate:** `DISPLAY=:99 python3 runner/vismach_poses.py --vismach
  $LINUXCNC_DIR/lib/python/vismach.py --linuxcnc-commit <sha> --trace
  tests/reference/linuxcnc/01_facing_and_od_turn_g64p0.001.trace.csv.gz --rows 25 --out
  modulathe_v2_poses.json` in the sim repo.

## `linuxcnc/vismach/intui_lathe_poses.json`, `intui_lathe_manifest.json`

- **What:** where LinuxCNC's Vismach puts the Intui lathe's tool tip and three box corners of
  one part per moving group (slides, spindle, turret disc and tool, tailstock), at 20 poses
  with assorted spindle and turret angles and the disc lifted or not. The manifest is the one
  written with the machine's STEP model, IntuiLATHE 5e1d093 with its PR 282, 2026-12-27. The
  reference of `crates/intuicam-io/tests/exported_machine.rs`.
- **Source:** `runner/vismach_poses.py --machine intui-lathe` of
  `niklasdathe/linuxcnc-lathe-sim` (sim PR 50), running LinuxCNC's own
  `lib/python/vismach.py` at commit `f6d2c4efbe7be7a5d8fd3aef4f9cd42fc2ee022f` on the sim's
  `vismach/intui_lathe_gui.py` scene, Mesa llvmpipe 25.2.8 under Xvfb, 2026-12-24. The
  manifest: `vismach/models/intui_lathe/manifest.json` there, exported from the owner's CAD
  (IntuiLATHE, `mechanics/design/sim_model.py`).
- **Licence:** as above: program output for our input; the scene, meshes and manifest are
  proprietary (see `LICENSE`).
- **Regenerate:** `DISPLAY=:99 python3 runner/vismach_poses.py --machine intui-lathe
  --vismach $LINUXCNC_DIR/lib/python/vismach.py --out intui_lathe_poses.json` in the sim repo.

## `linuxcnc/traces/c2_chamfered_shaft.{csv.gz,ngc,g54}`

- **What:** one run of LinuxCNC's real-time controller on the ModuLathe v2: the program
  IntuiCAM posts for a Ø20 × 40 shaft with a 2 × 45° chamfer (`.ngc`), the G54 work zero
  it ran with (`.g54`, `z r` in mm) and its 1 kHz trace (`.csv.gz`, 26 988 samples, columns
  of the sim's `hal/trace.hal`). The recorded input of the closed-loop C2 gate
  (`recorded_trace_cuts_the_part_within_the_closed_forms_and_the_readback` in
  `crates/intuicam-nc/tests/linuxcnc_sim.rs`), replayed on every push.
- **Source:** `runner/run_sim.py --trace` of `niklasdathe/linuxcnc-lathe-sim` at 9429244 on
  LinuxCNC `f6d2c4efbe7be7a5d8fd3aef4f9cd42fc2ee022f` (uspace), feed override 100 (`--feed-override 100`) (feed moves capped at the axes' 50 mm/s, so not valid for timing; issue #376), 2026-12-22
  (recorded again after the finishing moves of issues #445 to #448 and #450),
  saved by the live test `part_cut_from_the_trace_matches_closed_forms_and_the_readback`
  with `INTUICAM_KEEP_C2_TRACE=<path>.csv` (then `gzip -9 -n`).
- **Licence:** LinuxCNC is GPL-2.0; the trace is program *output* for our input. The
  program is IntuiCAM output (proprietary, see `LICENSE`).
- **Regenerate** when the planner or post changes the program enough that the gate's
  references no longer describe it: run the live test with `INTUICAM_KEEP_C2_TRACE` set.

## `closed_loop/<case>.{ngc,csv.gz}` (C3 corpus)

- **What:** the closed-loop C3 corpus: five sabotage programs with a known collision
  (`toolpost_into_jaws`, `cross_slide_into_tailstock`, `rapid_tool_into_jaw`,
  `rapid_into_bar`, `feed_with_spindle_stopped`; the line of the collision is marked
  `(EXPECT)`) and the C2 shaft's posted program (`chamfered_shaft_twin_setup`), each with
  the 1 kHz trace of its run on the ModuLathe v2 with the C2 plan's tool table and the
  twin's setup (G54 Z 8, X 0: the plan's chuck face on the twin's jaw face at machine
  Z −40). Replayed on every push by `recorded_sabotage_runs_are_refused_at_the_right_line`
  in `crates/intuicam-nc/tests/linuxcnc_sim.rs`, which also checks that the programs equal
  the ones the corpus builds.
- **Source:** `runner/run_sim.py --trace` of `niklasdathe/linuxcnc-lathe-sim` (sim PR 17 merged as acc8960; the TopPlate markers re-recorded 40 mm towards −X after issue #260 moved the toolpost, every other value bit-identical; issue #234) on
  LinuxCNC `f6d2c4efbe7be7a5d8fd3aef4f9cd42fc2ee022f` (uspace), the runner's default feed
  override 25 (feed moves capped at the axes' 50 mm/s, so not valid for timing; issue #376), 2026-12-12, saved by the live
  test `sabotage_runs_are_refused_at_the_right_line_live` with
  `INTUICAM_KEEP_C3_TRACES=<dir>` (then `gzip -9 -n`). `chamfered_shaft_twin_setup`
  re-recorded the same way at sim 8787166 on 2026-12-13, after the planner's Boolean
  operations moved to a fixed grid (issue #322) changed its program by a few µm, and again at sim 0309b48 on 2026-12-14, after its
  header lost the manual toolpost's reload finding (issue #380), and at sim 9429244 on
  2026-12-22, after the finishing moves of issues #445 to #448 and #450 and the
  clamping finding in the header (#443), and at sim 5005093 on 2026-12-23, after the
  contour passes (#485) and then the roughing passes (#479) were held to the spindle's
  power and the chuck, and at sim 24404ab on 2026-12-24, after tall shoulders were faced
  first (#536).
- **Licence:** LinuxCNC is GPL-2.0; the traces are program *output* for our input. The
  programs are IntuiCAM test input and output (proprietary, see `LICENSE`).
- **Regenerate** when the corpus or the planner changes a program (the replay test says
  so): run the live test with `INTUICAM_KEEP_C3_TRACES` set.

## `closed_loop/intui_turret_into_tailstock.{ngc,csv.gz}` (verify on the Intui lathe, #543)

- **What:** a program written by hand: a rapid to machine Z 70 at X 20 (diameter) with the
  tailstock parked, back, a stop at which the operator slides the tailstock to 274 on its
  scale, and the same rapid again (`(EXPECT)`), in which the back of the turret's disc runs into
  its head. The 1 kHz trace of its run ends where the simulator switched the machine off.
  Replayed by `a_crash_into_the_tailstock_where_the_operator_put_it_is_refused` in
  `crates/intuicam-cli/tests/verify.rs`.
- **Source:** `intuicam verify c2_shaft.stl --machine intui-lathe --edge-break 0 --tools
  paulimot-12mm --feed-override 1 --program … --linuxcnc … --lathe-sim …` on
  `niklasdathe/linuxcnc-lathe-sim` `7818880`, 2026-12-25 (gzip level 9).
- **Licence:** as above.

## `closed_loop/intui_x_slide_into_tailstock.{ngc,csv.gz}` (verify on the Intui lathe, #474)

- **What:** the program IntuiCAM posts for the C2 shaft on the Intui lathe (tool library
  `paulimot-12mm`, no edge break) with two last rapids added by hand: to machine Z 120, then
  across to machine X −35, where the X slide's sheet runs into the parked tailstock
  (`(EXPECT)`), and the 1 kHz trace of its run. Replayed by
  `a_crash_into_the_tailstock_of_the_intui_lathe_is_refused` in
  `crates/intuicam-cli/tests/verify.rs`.
- **Source:** `intuicam verify c2_shaft.stl --machine intui-lathe --edge-break 0 --program …
  --linuxcnc … --lathe-sim …` on `niklasdathe/linuxcnc-lathe-sim` at sim PR 53, LinuxCNC
  `f6d2c4efbe7be7a5d8fd3aef4f9cd42fc2ee022f` (uspace), feed override 100, 2026-12-24
  (gzip level 9).
- **Licence:** as above.
- **Regenerate** only when the lathe's X slide or tailstock changes: the same command.

## `closed_loop/occt_distances.{py,json}`

- **What:** Open CASCADE's exact distance (`BRepExtrema_DistShapeShape`) between ModuLathe
  v2 B-rep parts at 50 twin poses (re-measured after issue #260 moved the toolpost and so the model pose to X 10): slide parts (top plate and its guards, a carriage block,
  the Z bellows, the toolpost) approaching the tailstock and the headstock. The reference
  of `mesh_distances_agree_with_open_cascade` (C3 gate).
- **Source:** `python3 -I occt_distances.py <parts> ../machines/modulathe_v2/full_assembly_occt.json
  occt_distances.json`, OCP (cadquery-ocp) 8.0.1.1, 2026-12-12. `<parts>` are the part STEP
  files `full_assembly_occt.py` writes from the upstream FreeCAD files (not in the
  repository).
- **Licence:** the script and the numbers are IntuiCAM's (proprietary, see `LICENSE`); the geometry measured is
  ModuLathe by Maxim Kachurovskiy, MIT (`machines/modulathe_v2/LICENSE`).


## `closed_loop/c4_*.{ngc,csv.gz}` (C4 runs)

- **What:** the recorded runs of the closed-loop C4 gate (part vs B-rep and PMI) on the
  ModuLathe v2, twin setup (plan chuck face on the twin's jaw face, X0 on the axis):
  `c4_fillet_head` (the program IntuiCAM posts for `step/fillet_head_occt.step`) and
  `c4_collar_shaft_x{p0,p20,p100,m50}` (the program for `step/collar_shaft_fits_occt.step`
  with Ø20 h6 from its PMI, run with LinuxCNC's G54 X off by 0, +2, +10 and −5 µm on the
  radius: the deliberate setup errors of the gate). Replayed on every push by
  `collar_shaft_recorded_runs` and `fillet_head_recorded_run` in
  `crates/intuicam-project/tests/closed_loop_part.rs`, which also checks that the
  programs equal the ones posted today.
- **Source:** `runner/run_sim.py --trace` of `niklasdathe/linuxcnc-lathe-sim` at 24404ab on
  LinuxCNC `f6d2c4efbe7be7a5d8fd3aef4f9cd42fc2ee022f` (uspace), feed override 100 (`--feed-override 100`) (feed moves capped at the axes' 50 mm/s, so not valid for timing; issue #376), 2026-12-24
  (recorded again after tall shoulders were faced first, issue #536; the collar shaft once more
  at sim ee5822b on 2026-12-26, after the remark on IT6 joined its header, issue #641),
  saved by the live tests `collar_shaft_runs_live` and `fillet_head_runs_live` with
  `INTUICAM_KEEP_C4_TRACES=<dir>` (gzip level 9).
- **Licence:** LinuxCNC is GPL-2.0; the traces are program *output* for our input. The
  programs are IntuiCAM output (proprietary, see `LICENSE`).
- **Regenerate** when the planner or post changes either program (the replay test says
  so): `scripts/record_runs.sh` records these, the C3 shaft, the sleeve and the playback
  runs in one go. By hand: run the live tests with `INTUICAM_KEEP_C4_TRACES` set, then the OCCT script below.

## `closed_loop/showcase_sleeve_thread.{ngc,tbl,csv.gz}` (verify on a cut thread, #396)

- **What:** the one-setup program `intuicam verify` posts for
  `assets/models/showcase_sleeve.intuicam` (M24×1-6H inside), its tool table and
  LinuxCNC's 1 kHz trace of the run on the ModuLathe v2 twin setup (the plan's chuck face
  on the jaw face). The reference of `crates/intuicam-project/tests/verify_threads.rs`.
- **Source:** `intuicam verify assets/models/showcase_sleeve.intuicam --linuxcnc <lcnc>
  --lathe-sim <sim> --out <dir>` (its `program.ngc`, `tool.tbl`, `trace.csv`, then
  `gzip -9 -n`), `niklasdathe/linuxcnc-lathe-sim` at ee5822b on LinuxCNC
  `f6d2c4efbe7be7a5d8fd3aef4f9cd42fc2ee022f` (uspace), 2026-12-26, recorded again after
  threads were cut to the middle of their tolerance (issue #640) with an infeed of 27° (#642), and at sim a57d390
  on 2026-12-27, after the bar kept off the far wall of its hole (#713). A run of 58.1 s.
- **Licence:** LinuxCNC is GPL-2.0; the trace is program *output* for our input. The
  program is IntuiCAM output (proprietary, see `LICENSE`).
- **Regenerate** when the sleeve or the post changes its program (the test says so).

## `closed_loop/c4_occt_volumes.{py,json}`

- **What:** Open CASCADE's volume (`BRepPrimAPI_MakeRevol` + `BRepGProp::VolumeProperties`)
  of the part section cut from each C4 run, the independent reference of
  `occt_volume_check` (plan bound 0.01 %; measured 1.0e-5, because Open CASCADE builds a
  section edge within a fraction of a µm of parallel to the axis as an exact cylinder at
  one radius, while the cut journal tapers by 0.35 µm).
- **Source:** `python3 -I c4_occt_volumes.py <dir> > c4_occt_volumes.json` on the
  `INTUICAM_C4_DUMP=<dir>` output of the recorded C4 tests, OCP (cadquery-ocp) 8.0.1.1,
  2026-12-23.
- **Licence:** IntuiCAM's (proprietary, see `LICENSE`).

## `playback/<part>.{ngc,tbl,g54,csv.gz}` (playback timing)

- **What:** the programs IntuiCAM posts today for the collar shaft and the threaded sleeve
  on the default machine (ModuLathe v2), their tool tables, the G54 they ran with (`z r`,
  mm; the plan's chuck face on the sim's jaw face, as the C3 corpus does) and LinuxCNC's
  1 kHz trace of each run at a real 100 % feed (`--feed-override 1`). The reference of
  `recorded_playback_line_times_match_linuxcnc` in
  `crates/intuicam-nc/tests/linuxcnc_sim.rs` (machining playback P0): when each line
  starts on the timeline against `motion.program-line`.
- **Source:** `cargo run -p intuicam-project --example playback_programs -- <dir>`, then
  `runner/run_sim.py --ini configs/modulathe_v2/modulathe_v2_headless.ini --ngc <part>.ngc
  --tool-table <part>.tbl --g54-z <z> --g54-x 0 --feed-override 1 --timeout 260
  --trace <part>.csv` (the runs last longer than the runner's default limit of 30 s, #490)
  of `niklasdathe/linuxcnc-lathe-sim` at 24404ab on LinuxCNC
  `f6d2c4efbe7be7a5d8fd3aef4f9cd42fc2ee022f` (uspace), 2026-12-24, recorded again after
  tall shoulders were faced first, issue #536 (then `gzip -9 -n`). Runs of 145.2 s and 72.5 s.
- **`recessed_disc`** (issue #571): the same for a disc with a ring recess in its face, cut
  with a 3 mm face grooving tool as T10. Its tool table comes from the program, so the
  simulator needs no tool of its own for it. Recorded 2026-12-25 with linuxcnc-lathe-sim at
  a4ebe6d on the same LinuxCNC; a run of 78.6 s.
- **`thin_pin`** (issue #578): the same for a pin Ø3 × 30 turned in sections out of Ø10 bar.
  Recorded in the same way with linuxcnc-lathe-sim at a57d390, 2026-12-27, after the last
  contour stopped lifting past its clearance height (#713); a run of 122.9 s.
- **Licence:** LinuxCNC is GPL-2.0; the traces are program *output* for our input. The
  programs are IntuiCAM output (proprietary, see `LICENSE`).
- **Regenerate** when the planner or post changes the programs: the test reads the
  recorded program, so it stays valid, but it no longer describes what IntuiCAM posts.

## `scan/collar_shaft_profile.json`, `scan/scan_collar_shaft.py`

- **What:** a `profile-v1.json` of the collar shaft (`assets/models/collar_shaft.step`)
  with known diameter errors: +12 µm on the Ø20 in front of the groove, −30 µm on the
  Ø17 groove, −7 µm on the Ø20 behind it, 0 on the Ø30 collar, and the part clamped 4 µm
  off centre. **Simulated, not measured: no scanner has been built.**
- **Source:** IntuiSCAN (https://github.com/niklasdathe/IntuiSCAN, frames from
  commit `32e35af`, runtime of its PR 86; parameters `params/tls2.yaml` 1.0.0). Its optics and sensor simulation (`sim/e2e`) made
  the frames of a scan at 2 mm/s and 600 r/min and of ten calibration pins; its runtime
  (`intuiscan replay`, `calibrate`, `profile`) made the profile without seeing the shape.
  `scan_collar_shaft.py`, written for IntuiCAM, holds the shape and the errors.
- **Licence:** same owner as IntuiCAM; proprietary, see `LICENSE`.
- **Regenerate:** in an IntuiSCAN checkout, `cargo build --release`, then
  `PYTHONPATH=. python3 <IntuiCAM>/tests/reference/scan/scan_collar_shaft.py out.json`
  (about 3 minutes on 4 cores; needs numpy, scipy, matplotlib and pyyaml).

## `scan/collar_shaft_gdt_profile.json`, `scan/scan_collar_shaft_gdt.py`

- **What:** a `profile-v1.json` of the same shaft with the carriage stopped at ten places, to
  see the form of the sections. Put in: the axis of the Ø20 in front of the collar 5 µm off
  that of the Ø30 (coaxiality 10 µm) and three lobes of 2 µm amplitude on it (roundness
  4 µm). **Simulated, not measured: no scanner has been built.**
- **Source, licence:** as `collar_shaft_profile.json`, with the runtime of IntuiSCAN's pull
  request 96, which adds the form of a section. `scan_collar_shaft_gdt.py` holds the errors.
- **Regenerate:** in an IntuiSCAN checkout, `cargo build --release`, then
  `PYTHONPATH=.:<IntuiCAM>/tests/reference/scan python3
  <IntuiCAM>/tests/reference/scan/scan_collar_shaft_gdt.py out.json` (about 3 minutes).

## `scan/collar_shaft_faces_profile.json`, `scan/scan_collar_shaft_faces.py`

- **What:** a `profile-v1.json` of the same shaft scanned past both ends, with the flat faces
  and their uncertainty along Z. Put in: the groove and the collar 0.05 mm too far back and the
  shaft 0.45 mm too long. **Simulated, not measured: no scanner has been built.**
- **Source, licence:** as `collar_shaft_profile.json`, with the runtime of IntuiSCAN's pull
  request 228: the chamfers at the ends are no faces, and the ends have the radius behind them.
- **Regenerate:** in an IntuiSCAN checkout, `cargo build --release`, then
  `PYTHONPATH=.:<IntuiCAM>/tests/reference/scan python3
  <IntuiCAM>/tests/reference/scan/scan_collar_shaft_faces.py out.json` (about 3 minutes on 4 cores).

## `step/write_drilled.py`, `step/drilled_shoulder_occt.step`, `step/drilled_shoulder_occt.json`

- **Source:** built, measured and written by Open CASCADE 8.0 (`pip install cadquery-ocp`,
  LGPL-2.1 with exception; used offline only) with the script beside it, 2026-12-25. The part is ours.
- **Content:** a turned shaft with a rounded shoulder and a Ø6 hole across it; volume and area of
  the exact solid. Used by `crates/intuicam-io/tests/step.rs`.

## `step/write_material.py`, `step/collar_shaft_material_occt.step`, `step/cylinder_material_solidcraft.step`

- **Source:** our collar shaft given the material C45 ("Carbon steel", 7.85 g/cm³) and written by
  Open CASCADE 8.0 with the script beside it, 2026-12-25; and a cylinder Ø20 x 40 drawn by
  SolidCraft 0.72.0's CLI (`solid.cylinder`, then `physical_material.assign` with "Steel").
- **Content:** the material's name and density as each program writes it. Open CASCADE writes the
  density in g³·cm², which is no unit of density. Used by `crates/intuicam-io/tests/step.rs` and
  the app's tests.

## `identity/make.py`, `identity/*_solidcraft.step`, `identity/*_occt.step`

- **What:** one shaft in seven versions (`a` and six edits of it: a groove cut into a seat, the
  groove moved, another collar, a longer seat, another seat diameter, many at once). SolidCraft
  writes its lasting name on each face, so the names say which face is which before and after
  an edit. Three copies by Open CASCADE have no names; `groove_elsewhere_occt.step` is turned end
  for end and moved by (5, 7, 11) mm.
- **Source:** written with SolidCraft CLI 0.72.0 (command `file.export_step`,
  `persistent_face_names`) and Open CASCADE (`cadquery-ocp` from PyPI) by `make.py`, which was
  written for IntuiCAM.
- **Licence:** our own design; no third-party model.
- **Regenerate:** `python3 tests/reference/identity/make.py <solidcraft-cli>`
