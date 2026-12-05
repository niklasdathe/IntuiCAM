# Roadmap: from automatic turning CAM to a closed-loop manufacturing system

This answers an outside review of the `claude/practical-einstein-fv0gku` branch, which
proposed a machine digital twin, NC-driven simulation, full collision checks, tool
assemblies, physics, LinuxCNC connection and probing. The direction is right and is
kept. This file says where the plan is changed, in what order the work is done, and,
for every step, **what outside authority it is verified against** (`CLAUDE.md`,
rule 1): a standard, a closed form, a known working implementation compared on the same
input, or trusted published data. A step without one is not done.

## Assessment

Agreed, and taken over:

- **No release of programs with known critical findings.** The review found that a
  plan with a simulated gouge or rapid collision was exported like any other. Fixed
  first (see step 1).
- **Verify the posted program, not only the plan.** The post can still break what the
  plan got right (arcs, offsets, cycles, rounding). The program must be read back by an
  independent reader and simulated in every job.
- **A machine model that constrains planning** (travel, torque at speed, chuck,
  turret), tool assemblies (insert, holder, adapter, station), multiple setups,
  measured offsets, probing as part of the process, LinuxCNC as the first connected
  controller, a public benchmark.
- **Hard constraints are never traded** against productivity.

Changed:

- **Collision checks stay 2D for two-axis turning, but become exact.** The review
  proposes 3D continuous collision detection (BVH, Parry) for all pairs. For a two-axis
  lathe that is not needed: the part, the bar and the swept chuck are bodies of
  revolution, so a 3D tool body collides with them exactly when its *radial
  projection* does, the set of `(z, √(x² + y²))` over its points. Holders, drill chucks
  and jaws become 2D outlines by that projection; the jaws, which turn, become their
  revolved envelope. Sweeping convex pieces is then exact, and fast enough to run in
  every job and in the browser. 3D is needed for what is not a body of revolution
  relative to the spindle: turret indexing swing, tailstock body, C/Y-axis work, and
  machine slides against each other. That is phase 2's 3D layer, not the base.
  (Reference: the closed-form argument above; checked by comparing the 2D result with
  a sampled 3D distance test on the same holder STEP.)
- **Exact geometry is ranked after the program check.** The mesh is read at a 2 µm
  chord and the bench holds the section to 1 µm against its ground truth; that is not
  the weakest link today. Keeping the B-rep matters for PMI references, analytic arcs
  and dimensional reports, and comes in phase 1, after the gate and the readback.
- **Physics, optimisation and telemetry wait for measurements.** A cutting-force or
  deflection model that has never met a measured value is an opinion. They follow the
  first measured jobs, not precede them.
- **Product split** (IntuiCNC, IntuiTwin, ...) is not decided here; the crates are
  kept so that it stays possible.

## Order of work, each with its reference

### Phase 1: a production-safe two-axis program

| # | Step | Verified against |
|---|------|------------------|
| 1 | **Release gate**: findings carry a severity (info, quality, incomplete, critical); a program with a critical finding is not posted unless released on purpose, and then stops with `M00` before its first move. **Done.** | Closed form: a square tool fed `d` below a cylinder over `l` must report a gouge of exactly `(l + w)·d`, `d` deep, and be refused. ISO 12100 (risk before use), ISO 6983-1 (`M00`). |
| 2 | **Program readback in every job**: a strict reader of the G-code IntuiCAM writes (both dialects), independent of the post; the motions it reads are simulated against the same stock and part; spindle-off feeds, unknown words and moves past travel are critical. **Done** (`intuicam-nc`, run by every `Job`). | **LinuxCNC's `rs274` interpreter** on the same programs: every canonical motion it reports (`STRAIGHT_TRAVERSE`, `STRAIGHT_FEED`, `ARC_FEED`) must equal the reader's within 1 µm. Recorded canon files under `tests/reference/linuxcnc/` keep the test running without LinuxCNC. Fanuc: Fanuc 0i-TF manual only, **unverified** until a Fanuc control or a certified simulator is available. |
| 3 | **Tool assemblies with holders**: insert, holder (ISO 5608), adapter, drill chuck or collet holder, station; their radial projections swept in the simulation; holder collisions critical. Drills come with their holder (Paulimot MK2 chuck, ER collet holder in the toolpost). | ISO 5608 and ISO 13399 dimensions; manufacturer STEP models (Sandvik CoroPlus, ISO 13399 GTC packages) compared with the outlines built from the codes; closed form for the radial projection of a box. |
| 4 | **Machine limits in the plan**: X/Z travel, tool-change position, chuck and turret envelopes, max rpm per chuck. | **LinuxCNC `sim` lathe configs** (`configs/sim/axis/lathe.ini`): limits read from the INI must equal what LinuxCNC's own INI reader reports; a program that passes must also run in the sim without a soft-limit error, and one that fails must fail there too. |
| 5 | **Editable operations and overrides** (tool, feeds, allowances, strategy per operation), re-verified after every edit. | The same simulation and readback; LinuxCNC G71/G70 for edited roughing on the same profile. |
| 6 | **Exact geometry kept**: B-rep and PMI stored in the project; sections from analytic edges where the faces are planes, cylinders, cones, tori. | **NIST MBE PMI test models** (AP242) for PMI; Open CASCADE's reader on the same STEP for the edges; Pappus volume. |
| 7 | **Rest machining** and **back turning** (left-hand tools). | Closed-form corner areas; LinuxCNC G71 type II on pocketed profiles. |
| 8 | **Dimensional verification**: the simulated part against the tolerance zones of ISO 286 / ISO 2768. | ISO 286-2 tables (already used); ISO 14253-1 decision rules. |

### Phase 2: the real machine

| Step | Verified against |
|------|------------------|
| Machine assembly (headstock, chuck and jaws, slides, turret, tailstock) from parameters or STEP; 3D layer for indexing swing, tailstock and slides. | Distances checked against an independent 3D distance computation (sampled points, or Open CASCADE `BRepExtrema`) on the same STEP. |
| LinuxCNC configuration import (INI, tool table, parameters). | LinuxCNC's own readers on the `sim` configs. |
| Dynamic cycle time (acceleration, jerk, spindle ramp). | LinuxCNC's trajectory planner in `sim` (logged `motion` velocities) for the same program; later measured times. |
| Spindle torque–speed envelope replacing the fixed power fraction. | Motor data sheets (rated power, base speed); `P = 2π·n·M`. |
| Probing operations (`G38.2`–`G38.5`), tool-setter and workpiece cycles, simulated with contact and no-contact outcomes. | LinuxCNC `G38.x` semantics and `#5061`/`#5063`/`#5070` in the sim with a simulated probe input; ISO 230-10 for probe performance. |

### Phase 3: process planning

Multi-setup planning (second operation, carried in-process stock, datum transfer),
workholding (jaw geometry, grip length, clamping force), tubes and hexagon stock,
ISO 14649-12/121 workingsteps as the plan's exchange form. Verified against ISO
14649-121 example programs, chuck makers' clamping-force tables, and the bench.

### Phase 4: physics, after the first measurements

Local engagement and three-component forces (Kienzle `kc1.1`/`mc`, published tables
with edition and page), spindle and feed-axis load, workpiece and boring-bar
deflection (Euler–Bernoulli closed forms: `δ = F·L³/(3·E·I)` cantilever,
`F·L³/(48·E·I)` simply supported), single-degree-of-freedom stability lobes (Tlusty,
Altintas closed form), tool life (Taylor, published constants). Each model is
accepted only once it is compared with a measured value on the user's machine.

### Phase 5: connected manufacturing

LinuxCNC status and HAL telemetry through a small local adapter, predicted against
measured spindle load and cycle time, inspection reports in QIF (ISO 23952),
measurement uncertainty per GUM (JCGM 100), machine calibration per ISO 230-2
(positioning) and ISO 230-3 (thermal). IntuiCAM never sits in the real-time or safety
chain: feed hold, e-stop and probe triggering stay in the controller.

### Phase 6: advanced machines

C/Y/B axes, live tooling, sub-spindle, multiple turrets: the 3D layer becomes the main
check. Not before phases 1–2 are verified on a real lathe.

## Status

| Step | Status |
|------|--------|
| 1 Release gate | done |
| 2 Program readback | done: `intuicam-nc` reads every program back and simulates it; 6000 mutated programs, none accepted that LinuxCNC refuses, every one both accept moving alike |
| 3 Tool assemblies with holders | in progress: holder codes per ISO 5608:2012 Tables 3, 5, 6; holder bodies (ISO 5610 symbols) from the code, or measured (Paulimot set, on the seller's photo); their convex parts swept in the simulation and in the readback against the standing material, and every sweep against the chuck; both critical. Open: measured plan views of all nine Paulimot tools (parting, threading, boring bars included), drills with their holders, adapters and stations |
| 4 Machine limits | started: tool changer (turret by default; toolpost changed by hand; gang plate), bar size against the machine and chuck, each tool's moves against the slide strokes |
| 5–8 | planned |

## Backlog (the next session starts here)

In order; each item names its reference, as in the phase tables above.

1. **Paulimot holders matched to the photo** (step 3). The owner marked on the photo
   that the head-to-shank transitions are steps, not 45° chamfers, and that the heads
   are relieved behind the insert (SDJCR's curved top right, the SCLCR/SCLCL chamfers,
   the SDNCN's lower, steeper flanks, the SSSCR's right flank). Plan: measured plan
   views as rows along the shank (`tests/reference/tooling/paulimot_photo.py`), kept in
   the library, split into convex parts for the sweep; the generic ISO model steps at
   `l2`; the QA1212R parting and LW1212R threading holders swept like the turning
   holders; the boring bars (SWUCR1012J06, LN12R) as plan views only, because a bar's
   radial projection depends on its height (`min_bore_diameter` covers them). Reference:
   the photo, calibrated on the DCMT insert's ISO 1832 width; then an overlay of all nine
   tools over the photo for the owner.
2. **Threads and chamfers picked in the viewer**: the user selects a cylindrical face
   for a thread (ISO 261 size suggested from its diameter) and an edge or face for a
   chamfer. **Deburring by default**: every sharp edge broken per ISO 13715 (edge
   states, default size stated in the drawing note), unless the user turns it off.
3. **Drills with their holders** (Paulimot drills in an MK2 chuck, ER collet holder
   in the tool post): radial projection of a body of revolution about the drill axis
   on the spindle axis is its half section. Reference: DIN 228 (Morse taper), ISO
   15488 (ER collets).
4. **Machines**: the Haas drum turret's geometry from its STEP model (offline, the
   model is not in the repository); the ModuLathe v2 chuck jaws from its FreeCAD
   assembly; chucks as STEP models with realistic clamping and the shortest bar per
   chuck (step 4 of phase 1).
5. **Threads** checked against ISO 261, ISO 965-1 and ISO 965-2 tolerance tables
   (task open: values from the owner's licensed copies, not committed).
6. **Bench**: P1 seed corpus and CI subset; P2 back-simulated G-code with holders and
   chuck; P3/P4 removal against tolerance, Ra from the simulation, forces; P5/P6
   real-part corpus and operation order.
7. **Releases**: a native build offered for download (Windows, macOS, Linux) beside
   the web build; CI green on every push (`fmt`, `clippy -D warnings`, tests, wasm
   build).

## Validation machines

Two real machines anchor the machine model until the user's own lathe is described:

- **Haas Desktop Lathe**: six-station drum turret indexing about an axis parallel to
  `Z`, 2.5 in chuck, about 70 × 70 mm of travel. Haas's own STEP model (not in the
  repository) is read by IntuiCAM's reader and by Open CASCADE, solid by solid: all
  21 solids, placed by the assembly's product structure, agree in volume and area to
  0.5 %, centroid to 0.05 mm and box to 6 µm. The chuck body and stepped jaws in the
  machine profile hold the model's radial projection. Published figures could not be
  read from here and are marked unverified.
- **ModuLathe v2** (MIT): 125 mm chuck, MT5 spindle, 136 mm cross slide, a tool block
  holding one tool, changed by hand. Its README figures are checked against its own
  FreeCAD assembly (MT5 bore Ø44.40 against DIN 228-1's 44.399; 38 mm through hole).

Open CASCADE is used only offline, as a reference, never in a shipped build.
