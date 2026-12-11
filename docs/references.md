# Test references

Each algorithm and data table and the authority its tests are checked against.

| Area | Reference | Status |
|---|---|---|
| Insert codes (`iso.rs`) | DIN ISO 1832:2017-06: Table 1 (shapes, corner angles), Table 2 (clearance), Annex A Table A.1 (size symbols, transcribed and checked against the edge-length formulas of its note; V at 31.75 mm gives 54 where the formula gives 55.35, the table is followed), Table A.2 (metric round), Annex B Table B.1 (thickness), Table 9 (corner radius) | ✔ checked against the standard's text; this fixed size D07 (now 6.35 mm, was read as 5.56) and added shapes A, B, thickness 12 and W size L3 |
| Holder codes (`iso.rs`) | ISO 5608:2012 Tables 3, 5 and 6 (style letters with cutting edge angle, straight or offset shank, side or end cutting; hand; tool length l1) and the §2.2.2 example | in tests |
| Holder bodies (`holder.rs`) | f per shank width (ISO 5610, Hoffmann Group data sheets: b 12 → 16, b 25 → 32; PCLNR 2525M12 l1 150); radial projection = plan view at centre height (ISO 5608 §3.6.1, h1 = h); Paulimot bodies measured on the seller's photo (`tests/reference/tooling/`) | in tests; **unverified**: f for other widths and straight shanks, l2 = 4/3·b, l1 = 8·b for a dash; the 45° head-to-shank chamfer is the Paulimot holders' shape, not a standard |
| Material groups / `kc1.1`, `mc` (`material.rs`) | DIN ISO 513:2014-05 Table 5 (main groups P, M, K, N, S, H and colours); the 41 groups of VDI 3323 with `kc1.1` and `mc` from ISCAR's catalogue, "Materials and grades: material groups", page 1112, and for `mc` of groups 38–41 ISCAR's leaflets 5088/5092; Kienzle law per Sandvik formula sheet | ✔ transcribed and spot-checked in tests; the leaflets differ from the page in groups 2, 4, 36, 37 (page followed); POM, densities and speed factors **unverified** |
| Theoretical roughness | `Ra ≈ f²/(32·rε)` (Sandvik formula sheet; Shaw, *Metal Cutting Principles*; Ra per ISO 21920-2) | in tests |
| Cutting power, chip thickness, spindle speed | Sandvik turning formulas: `Pc = vc·ap·fn·kc/60000`, `hm = fn·sin κr`, `n = 1000·vc/(π·D)` | in tests |
| Revolved meshes, volumes | Pappus–Guldinus theorem, closed form | in tests |
| Tool angles (`tool.rs`) | ISO 3002-1 κr, εr, κr' with ISO 5608 / ISO 1832 letter values | in tests |
| General tolerances | DIN ISO 2768-1:1991-06 Tables 1–3 (checked against the standard); ISO/DIS 2768:2025 Tables 1–2 (same values, no chamfer table) | **verified** |
| IT grades | DIN EN ISO 286-1:2019-09 Table 1, IT01–IT18 up to 3150 mm, generated from the standard's text; checked with its Note 2 (×10 every fifth grade) | **verified** |
| Fundamental deviations (`fits.rs`) | DIN EN ISO 286-1:2019-09 Tables 4 and 5 transcribed (≤ 500 mm), holes by its rules 4.3.2.5 with Δ (Table 3); its worked examples 90 F7, 90 f7, 28 P9, 20 K7, 40 U6, 60 M6; and 5904 limit deviations of 34 letters read from DIN EN ISO 286-2:2019-09 Tables 2–29 (`tests/iso_286_2.rs`, run with `ISO_286_2_TEXT` set to the standard's text, which is licensed and not in the repository) | **verified** |
| Classes for general use (`fits.rs`) | DIN EN ISO 286-1:2019-09, 4.4, Figures 10 and 11 (first choice framed); every class listed is one `fits.rs` gives (`x6`, `X7` not covered) | **verified** |
| Toleranced diameters in the plan (`intuicam-cam/src/fit.rs`) | a cylinder with a class is finished to the middle of its zone: the finishing pass at Ø20 h6 and Ø12 H7 sits exactly (target − nominal)/2 off the plain cylinder's offset (ISO 286-2 Tables 22 and 6); the finest grade finish turning holds, IT6, is shop practice | regression; IT6 limit **unverified**: find a handbook table (achievable IT grade by process) with edition and page |
| Fits from STEP semantic PMI (`intuicam-io/src/pmi.rs`) | `tests/reference/step/collar_shaft_fits_occt.step`, written by Open CASCADE 8.0's AP242 GD&T writer (Ø20 h6, Ø12 H7); the attributes read as NIST's STEP File Analyzer and Open CASCADE's reader read them (letter, IT grade); units, explicit limits and an `IT` prefix on a hand-written file (Ø8 H8 = 0/+0.022, ISO 286-2) | **verified** |
| Drilled-hole tolerance (`intuicam-tooling::drilling`, `intuicam-cam::dimension::apply_drilling_capability`) | Drill's own diameter h8 (DIN 1897:2006-11 Table 1, verified; limits from ISO 286-1 Table 1 / ISO 286-2, tested for Ø12, Ø16, Ø18); hole range `[D + ei(h8), D + IT_n(D)]`, n = 12 HSS, 9 solid carbide; a drilled-only bore whose zone does not contain the range is indeterminate (ISO 14253-1), never conforming | in tests; **all process values unverified**, see "Sources for drilled-hole tolerance" below |
| Roughness grades | ISO 1302 N1–N12 | in tests |
| Bar diameters (`stock.rs`) | EN 10060:2003 Table 1 | 10–19 and 110–165 mm checked against an excerpt; **rest unverified** |
| Metric threads (`thread.rs`) | ISO 68-1 basic profile built from its fundamental triangle (closed form); ISO 724 / DIN 13-1 diameters as widely tabulated; ISO 261 coarse pitches and ISO 965-1 Table 1 g/G deviations compared with FreeCAD's PartDesign hole tables (commit 8c0b399d), deviations also within 3 µm of `15 + 11·P` | in tests; **ISO 261 and ISO 965-1 values unverified** against the standards; tolerance grades not implemented |
| Threading passes (`intuicam-cam::thread`) | LinuxCNC's G76 cycle: three recorded expansions (`tests/reference/linuxcnc/g76_*`: external and internal, R 1 / 1.5 / 2, Q 0 / 29.5, 0–2 spring passes) equal our passes move for move | in tests |
| Threads in the plan (`plan.rs`) | ISO 965-1 crest d + es turned by the finishing pass, DIN 13-1 depth h3, run-out ending in the undercut groove (also through an ISO 13715 break on the undercut's rim, `thread.rs` test), synchronised time L/(P·n), verified by simulation (no gouge or rapid hit outside the thread zone) on the collar shaft; internal threads (threaded sleeve): bore to D1 + EI (ISO 965-1), depth 5/8·H (ISO 68-1), run-out into the undercut, the insert's swept body kept clear of the wall behind | in tests (`threading.rs`, `planned`); pass count (≥ 3, ≤ 0.16 mm mean) and 0.08 mm last pass are shop practice, **no standard**; to compare with a handbook infeed table |
| Thread output (`intuicam-post`) | LinuxCNC's interpreter (`rs274`) runs the threaded collar shaft and the internally threaded sleeve programs, as `G33` passes or as one `G76` cycle (I > 0 inside), and commands the planned positions with every pass synchronised at the pitch | in tests (`post.rs`, needs `LINUXCNC_RS274`); Fanuc `G32` checked by the ISO 6983 replay only; Fanuc `G76` not written (no reference to check its pass rule against) |
| Feature recognition | ISO 14649-12 entity names; analytic construction drawings | in tests |
| Edge finish (`intuicam-analysis::edges`) | closed form: a break or chamfer of legs c on an edge of angle θ removes ½·c²·sin θ (c²/2 on a square edge), revolved by Pappus to 2π·(r ∓ c/3)·c²/2; a chamfer picked on a cone gives back the difference of the two triangles; the collar shaft's drawing for which of its edges are sharp (all four square convex edges broken, the modelled 1 × 45° chamfer's two 135° edges not, the back edge left to parting off) and its planned program simulated without a critical finding or more material left (`intuicam-project/tests/edges.rs`) | in tests; ISO 13715:2019 notation of the default `−0.1 / −0.3` note **unverified** against the standard's text; the 120° limit for a sharp edge is IntuiCAM's own, **no standard** |
| Threads and chamfers picked in the app (`intuicam-app::select`, `view3d`) | the collar shaft's drawing: a point on each face, at any angle about the axis, names that face, near an edge the edge; a click at the centre of a Ø20 bar seen at rest (ISO 841 axes) meets the cylinder between the facet's chord and the circle; the thread offered is `thread::suggest`'s, ISO 261 coarse first | in tests; the UI itself by screenshots |
| Profile extraction | analytic sections revolved to meshes; later: STEP files from NIST CAx-IF / ISO 10303 test suites | partial |
| Axis detection | analytic solids of revolution; boxes as negatives, a cube on its 3-fold body diagonal (octahedral group: no axis of continuous symmetry) | in tests |
| Details off the axis (`detail.rs`) | definition of a surface of revolution: every point lies on the boundary of the axial section; a flat at x = 8 on Ø20 lies 2 mm inside | in tests |
| Closed surface (`TriMesh::open_edges`) | 2-manifold boundary of a solid: every edge borders two faces; a box less one face has four open edges | in tests |
| Robustness (`intuicam-bench robust`) | no standard: broken ISO 10303-21 syntax, missing and cyclic references, out-of-range numbers, open, inverted, degenerate and non-finite meshes, solids that are not of revolution; each must end in a clear error or a clean program, and the doubtful ones must be refused or flagged | regression run |
| Unsupported slenderness (`lib.rs`) | about 3 × D out of the chuck without the tailstock | **shop rule, unverified**: find a manufacturer recommendation |
| Configuration space | Minkowski sum of rectangles; Steiner formula for the area of `M ⊕ disc` | in tests |
| Roughing levels | closed form `n = ⌈Δ/ap⌉` equal steps: our design choice, *not* G71's (LinuxCNC's G71 steps by exactly I from the start and leaves the rest to its contour pass) | in tests |
| Finishing contour | offset of a cylinder by rε is exact | in tests |
| Material left by every operation | closed form for a radius `r` in an inside corner of angle α: `A = r²·(cot(α/2) − (π−α)/2)` (`tests/operations.rs`, `tests/plan.rs`) | in tests |
| Drilling depth | drill point length `r / tan(σ/2)` (ISO 5419 point angle) | in tests |
| Internal grooving (`plan.rs`) | closed form: the blade (rc 0.2) leaves only its two corners in the sleeve's undercut, `2·A(0.2, 90°)`; it enters along the narrowest bore in front | in tests (`plan.rs`) |
| Paulimot 12 mm set (`library.rs`, first library) | The seller's page and table of technical data for set 2133 (holders, shanks, lengths, uses, inserts; TiN-coated carbide); geometry from the ISO 5608 / ISO 1832 codes | codes in tests; **unverified**: parting width and reach (3 mm, 10 mm), threading pitch range (0.5–1.5 mm) and smallest bores (Ø14) of the seller's own JCL15/CK3 tools, not on the sheet |
| Internal tools (`library.rs`) | T13 internal 60° threading tool (pitch 0.5–2, min bore Ø12) and T14 internal 3 mm grooving blade | **unverified**: typical catalogue values, to check against a Sandvik / ISCAR catalogue page |
| Arc fitting (`intuicam-geom::arc_fit`) | closed forms: the circumcentre (Thales: right triangle → hypotenuse midpoint), points sampled from a known circle give that circle back within the sagitta `r (1 − cos(θ/2))`, a circumscribed corner polygon gives an arc on its tangent points' bisector no farther than `ρ − rε`; the deviation bound checked by dense sampling of the arc | in tests |
| Arcs in the program (`intuicam-post`) | LinuxCNC's interpreter: every `ARC_FEED` ends on a planned point, its centre (from our `I`/`K`) keeps every replaced planned point within the 3 µm tolerance (+ rounding), and its rotation sign matches the way the plan turns (ISO 6983 G02 clockwise seen with Z right, X up); `I` read unscaled in G7 (`read_i` vs `read_x`, `interp_read.cc`) | in tests (`post.rs`); Fanuc `I` as a radius per its manuals, **unverified** (ISO 6983 replay only) |
| Long comments (`intuicam-post`) | LinuxCNC's interpreter rejects blocks longer than 255 characters ("Command too long", `LINELEN`); comments are wrapped at 72 | in tests |
| Parting off | kerf = blade width; part separates (Sandvik parting and grooving guide) | in tests |
| Operation order | common turning practice (Sandvik Coromant, *Metal Cutting Technology*) | in tests |
| Operation names & STEP-NC Part 21 (`stepnc.rs`) | ISO 14649-12:2005(E) Annex A (`turning_schema`), Annex D/E examples (`TURNING_TECHNOLOGY` WR1, `CUTTING_IN` WR1 `allowance=$`, `WORKPLAN`, `SETUP`, `WORKPIECE_SETUP`) and ISO 14649-121:2005(E) Annex A (`turning_machine_tool_schema`) | **verified** (schema attribute arities & WHERE rules enforced in `stepnc.rs` tests) |
| Peck drilling | "no pecking up to 3×D, then every 1.5×D" | **rule of thumb, unverified**: find a manufacturer recommendation |
| Roughing | LinuxCNC 2.10 G71 on a stepped shaft (`tests/reference/linuxcnc/`): passes end on the same D-offset profile; material left agrees to 2·10⁻⁴ mm² of 466 mm² once the nose fillet `rε²(1 − π/4)` is added (`intuicam-cam/tests/g71_linuxcnc.rs`) | **in tests** |
| G-code, LinuxCNC dialect | LinuxCNC's own interpreter `rs274` (LinuxCNC 2.10.0~pre2, commit `f6d2c4e`): the posted program is interpreted and every commanded position compared with the plan (`intuicam-post/tests/post.rs`) | **in tests** (with `LINUXCNC_RS274`) |
| Imaginary tool tip | LinuxCNC `latheorigin_x`/`latheorigin_z` (`src/emc/rs274ngc/interp_queue.cc`): orientation 2 → `(−rε, −rε)`, 3 → `(−rε, +rε)` | in tests |
| G-code, Fanuc dialect | Fanuc 0i-TF operator's manual (system A: `G99`, `G50 S`, `T0101`) | replayed with ISO 6983 modal semantics only; **unverified** against a Fanuc control or simulator |
| STEP import & analytic B-rep (`intuicam-io`) | Pappus volume and surface area of the collar shaft revolved in the solidcore kernel, written as AP242 and read back; mesh volume within `chord × area`; manifold mesh (χ = 2); direct `AnalyticFace` extraction from `solidcore_record::brep::Brep` (`Plane`, `Cylinder`, `Cone`, `Sphere`, `Torus`) matching drawing geometry within `1e-9` mm (`intuicam-io/tests/step.rs`) | **in tests** |
| STEP import, real file | `assets/models/three_jaw_chuck.step` (Autodesk Translation Framework / ST-Developer, AP214): each solid's mesh volume against solidcore's exact B-rep volume (agree to 1.4·10⁻⁵), meshes watertight; 7 faces need fitted pcurves (NURBS edge on a periodic spline surface); placed `AnalyticFace`s populated | in tests; later: NIST CAx-IF / ISO 10303 test files |
| STL import | 3D Systems *StereoLithography Interface Specification* (1989) record layout; unit tetrahedron volume 1/6 | in tests |
| Job pipeline, project file (`intuicam-project`) | no outside reference: stages equal the crates called directly; a stage reruns exactly when an input changes; finishing feed follows `Ra = f²/(32·rε)` when the target changes; JSON round trip exact (`serde_json` `float_roundtrip`) | regression tests |
| Command line (`intuicam-cli`) | the drawing of the sample part (Ø30 × 60, operations); the program written equals the library's; its LinuxCNC output interprets in `rs274` without error | in tests |
| App views (`intuicam-app`) | ISO 841 / DIN 66217 axes for the camera at rest, orthonormal right-handed basis; arc length along a polyline | in tests; the UI itself is checked by screenshots only |
| SolidCraft plugin (`intuicam-plugin`) | SolidCraft's plugin interface (`craft:plugin@0.2.0` WIT) and `model.mesh` reply; its own `solidcraft-cli plugin check` and `plugin test` on the built component; rigid motion of the part leaves the program unchanged; ISO 2768-1 classes; the program equals the job's | in tests |
| LinuxCNC INI and tool-table reader (`intuicam-tooling::linuxcnc`) | LinuxCNC Configuration documentation ("INI Configuration", `[TRAJ]`, `[AXIS_X]`/`[AXIS_Z]`, `[JOINT_n]`, `[EMCIO]`, `[SPINDLE_0]`), "Lathe Configuration" (radial `X` limits), "Tool Table Format" (`T`, `P`, `X`, `Z`, `D`, `I`, `J`, `Q`), ISO 31-1 / NIST SP 811 (`1 in = 25.4 mm` exact); compared against LinuxCNC's own `bin/inivar` (`sim/linuxcnc/read_ini.py`) on upstream `configs/sim/axis/lathe.ini` and all four `sim/linuxcnc/*.ini` | **in tests** (`linuxcnc.rs`, `intuicam-nc/tests/linuxcnc_sim.rs` with `LINUXCNC_DIR`) |
| Machine soft limits, arc extrema, feasible `G54` window, chuck max RPM (`intuicam-nc::limits`) | Closed form for circular arc bounding boxes (endpoints + cardinal angles `0, π/2, π, 3π/2`); closed form for feasible `G54` work-zero intersection `⋂_i [MIN − (p_min,i + o_i), MAX − (p_max,i + o_i)]`; DIN 6350 / ISO 3442 chuck speed limit; verified differentially against a live headless LinuxCNC `uspace` controller (`sim/linuxcnc/run_sim.py`) on all four built-in machines (`bench-linuxcnc`, `modulathe-v2`, `haas-desktop-lathe`, `generic-fanuc`) and 5 pass/fail soft-limit oracle cases | **in tests** (`limits.rs`, `tests/limits.rs`, `tests/linuxcnc_sim.rs` with `LINUXCNC_DIR`) |
| Dimensional verification (`intuicam-cam::dimension`, `Job::dimensions`) | DIN EN ISO 286-1/2:2019-09 (`h6`, `H7`, etc.), DIN ISO 2768-1:1991-06 Table 1 (general tolerances `f`/`m`/`c`/`v`), ISO 14253-1:2017 §5.2–5.4 decision rules (conformance `[LSL+U, USL−U]`, uncertainty, non-conformance zones), closed-form half-open scan-line slicing with vertex-station extrema | **in tests** (`dimension.rs`, `intuicam-project/tests/dimensions.rs`) |
| Spindle torque–speed envelope (`intuicam-tooling::machine`, `cutting.rs`) | ISO 80000-4 (`P = 2π·n·M / 60 000`) and standard 4-pole motor torque–speed checkpoints (`1.5 kW @ 1440 rpm = 9.947 N·m`, `11 kW @ 1500 rpm = 70.028 N·m`); low-RPM torque throttling on large-diameter roughing | **in tests** (`machine.rs`, `cutting.rs`) |
| Dynamic cycle time & axis dynamics (`intuicam-tooling::linuxcnc`, `intuicam-nc::timing`) | Closed-form rest-to-rest trapezoidal/triangular kinematics, centripetal limit `v ≤ √(a·R)`, exact `G96` CSS integral, LinuxCNC `bin/inivar` (`MAX_ACCELERATION`), and live LinuxCNC `motmod` trajectory execution (`sim/linuxcnc/run_sim.py` triangular reversals, trapezoidal+arc, and CSS facing) | **in tests** (`timing.rs`, `linuxcnc_sim.rs` with `LINUXCNC_DIR`) |
| Probing operations & repeatability (`intuicam-nc::probe`) | LinuxCNC RS274NGC `G38.2`–`G38.5` straight probe specification (contact, miss, and already-in-state `#5070`/`#5061`/`#5063` behavior), live LinuxCNC `uspace` + HAL `comp` (`motion.probe-input`) oracle (`sim/linuxcnc/run_sim.py` `--probe-z-le`/`--probe-x-le`/`--probe-always`), closed-form overtravel `v²/(2·a)`, and ISO 230-10:2022 §6.2 unidirectional repeatability (`2·s`) | **in tests** (`probe.rs`, `linuxcnc_sim.rs` with `LINUXCNC_DIR`) |
| 3D machine assembly & distance layer (`intuicam-geom::distance`, `intuicam-tooling::assembly`, `intuicam-nc::limits`) | Ericson *Real-Time Collision Detection* §5.1.5/§5.1.9 (point–triangle, segment–segment), 17-axis SAT 3D triangle intersection, Haas Desktop Lathe & ModuLathe v2 OCCT STEP measurements (`Toolpost60Simple` 60 mm block, `Head-SpindleFront` Ø82 mm nose, Haas chuck/jaw profiles), closed-form turret swing & box-corner gaps, unpruned brute-force O(N·M) distance oracle, and independent dense barycentric 3D surface-sampling oracle | **in tests** (`distance.rs`, `assembly.rs`, `tests/limits.rs`) |
| Workholding physics & clamped stock (`workholding.rs`, `workpiece.rs`, `multi_setup.rs`) | DIN EN 1550 / ISO 16156 residual clamping floor (`F_sp ≥ 1/3 · F₀`), VDI 3106 centrifugal force `F_c = Σ m_j · r_cg · ω²` & slip safety factors, EN 10278 hexagon swept/inscribed diameters (`2s/√3`), closed-form soft-jaw shoelace area, 180° Pappus volume conservation of carried `G54` → `G55` blank, and clamped stock (`-grip_length..0`) in all 2D/3D simulations & renders; standalone community simulator `niklasdathe/linuxcnc-lathe-sim` | **in tests** (`workholding.rs`, `multi_setup.rs`, `validate_configs.py`); **unverified**: default friction coefficients (`µ = 0.25` serrated / `0.15` bored), representative 8"/bench chuck `F₀` & jaw mass estimates, and `(0.35·D).clamp(6, 15)` minimum grip guideline |

## Running the LinuxCNC differential tests

LinuxCNC is not packaged for Ubuntu 24.04, so the interpreter and `uspace` sim are built from source
(GPL-2.0; only their *output* and IPC state are compared, no code is copied):

```bash
git clone --depth 1 https://github.com/LinuxCNC/linuxcnc.git && cd linuxcnc/src
sudo apt-get install autoconf automake intltool asciidoctor libboost-python-dev libtirpc-dev \
  libreadline-dev libedit-dev libfmt-dev libudev-dev libmodbus-dev libgpiod-dev libcap-dev \
  libxmu-dev libxinerama-dev libglu1-mesa-dev python3-dev python3-pybind11 tclx8.4 \
  bwidget yapps2 kmod
./autogen.sh
PATH=/usr/sbin:/usr/bin:/sbin:/bin ./configure --with-realtime=uspace --disable-gtk --disable-gui \
  --without-libusb-1.0 --disable-check-runtime-deps --disable-build-documentation
make -j"$(nproc)"
```

Then point the tests at `LINUXCNC_DIR` (the LinuxCNC root) and the `rs274` wrapper:

```bash
printf '#!/bin/sh\nLD_LIBRARY_PATH=%s/../lib exec %s/../bin/rs274 "$@"\n' "$PWD" "$PWD" > rs274.sh
chmod +x rs274.sh
LINUXCNC_DIR="$(dirname "$PWD")" LINUXCNC_RS274="$PWD/rs274.sh" \
  cargo test -p intuicam-tooling -p intuicam-nc -p intuicam-post
```

## Sources for drilled-hole tolerance (accessed 2026-12-11)

Reported by web-search result snippets only; the manufacturers' sites and the DIN texts were not
reachable or are paywalled from the build session, so **every value below is unverified**. Only the
quoted sentence is recorded; no tables or files are copied.

- Drill diameter h8: DIN 1897:2006-11 Table 1 (`d` column headed h8; checked against the owner's copy on 2026-12-11; no text committed). Its l1/l2 per diameter range also match the Paulimot library's stub drills. For DIN 338 and DIN 1414-1, as quoted by:
  - Hoffmann Group, <https://www.hoffmann-group.com/US/en/hus/p/113265-10>: "Stub drill HSS-E, TiAlN, ⌀ DC h8: 10mm" (DIN 1897 stub drill).
  - Cromwell, <https://www.cromwell.co.uk/shop/cutting-tools/stub-drills/hss-straight-shank-stub-drills-bright-finish-metric/f/133>: diameter tolerance h8, shank f11 (DIN 1897 / BS 328 Part 1).
  - Dormer Pramet, <https://dormerpramet.com/br/en/p/5966691>: "h8 – Industry Standard Tool Tolerance Zone" (DIN 338 HSS jobber drill).
  - Engineers Edge snippet of BS 328: drill diameter tolerance h8 (0 to 1 mm: +0.000 / -0.014 mm).
  - Open item: confirm against the DIN 338 and DIN 1414-1 texts (DIN 1897:2006-11 checked 2026-12-11).
- Solid carbide hole grade (IT9 used, two manufacturers agree on IT9 or finer):
  - Mapal, <https://shop.mapal.com/medias/sys_master/root/h98/h23/8915439779870/MicroDrills_EN/MicroDrills-EN.pdf>: achievable bore tolerance IT9 for its micro solid carbide drills (Ø0.8 to 2.9 mm).
  - Sandvik Coromant CoroDrill 860, <https://www.sandvik.coromant.com/en-us/tools/drilling-tools/solid-carbide-drills/corodrill-860/how-to-use-corodrill-860>: "achievable hole tolerance H8–H9" (3–20 mm).
  - Dormer Pramet, <https://dormerpramet.com/br/en/holemaking-offer>: solid carbide drills keep "accuracy up to H8 hole tolerance".
  - Carbide oversize "usually between 20 µm and 40 µm": <https://www.mmc-carbide.com/permanent/courses/68/accuracy---quality.html> (snippet).
- HSS twist-drill hole grade (IT12 used; **no manufacturer source found**, open item):
  - <https://deepholedrilling.org/guide/tolerances/>: conventional twist drilling IT9 to IT12 (snippet).
  - <https://www.meetyoucarbide.com/drilling-reaming-and-boring-in-hole-machining/> and <https://mechcodex.com/reference/machining-tolerances-by-process>: HSS twist drills IT13 to IT11 (snippets; secondary sites).
  - Machinery's Handbook, 31st ed., table "Oversize Diameters in Drilling" (p. 962, per the search snippet, from U.S. Cutting Tool Institute tests on over 2800 holes in steel and cast iron): holes are generally oversize; HSS oversize "about 1 % of the drill diameter" was quoted by a secondary source (snippet).
  - Open item: find the Gühring "Drill hole qualities" table (technical section, <https://guehring.com/wp-content/downloads/EN/Catalogues-Special-Programmes/GUE_technical-section_EN.pdf>, not reachable from the session) or a Sandvik / Dormer / OSG table for HSS drills, and replace IT12 by a cited value.
- No ISO standard gives the achievable IT grade of a process; ISO 286 and ISO 14253-1 give only the zones and the decision rule.
