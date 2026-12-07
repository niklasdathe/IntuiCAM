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
- **Four-repository ecosystem split**:
  - **IntuiCAM** (`MIT OR Apache-2.0`, pure Rust): host-independent CAM core, 2D/3D
    simulation, G-code post and readback; kept free of heavy non-Rust simulator
    baggage (only minimal text `.ini`/headless fixtures or CI-fetched external oracles —
    no Vismach models, large machine meshes, or Docker images inside `IntuiCAM`).
  - **IntuiGUI** (to be rewritten in Rust): shares the 3D machine viewport and kinematic
    crates with `IntuiCAM` and talks to LinuxCNC strictly over a thin local IPC/HAL
    bridge, keeping both `IntuiCAM` and `IntuiGUI` cleanly decoupled from LinuxCNC's GPL
    runtime.
  - **Standalone virtual LinuxCNC repo** (e.g. `linuxcnc-lathe-sim`, community-usable):
    owns the full interactive virtual lathes (`ModuLathe v2` + 6-station desktop turret
    lathe), modular HAL simulation (spindle encoder, tool changer, simulated `G38.x`
    probe), Vismach 3D models (MIT-attributed `ModuLathe v2`; clean original/parametric
    desktop turret lathe without redistributing proprietary Haas STEP files), and
    standard LinuxCNC `#INCLUDE` configs for stock `AXIS`, `QtDragon`, `Gmoccapy`, and
    headless CI — compatible with standard published LinuxCNC setups.
  - **IntuiDATHE** (`https://github.com/niklasdathe/IntuiDATHE`): umbrella repo
    composing `IntuiCAM`, `IntuiGUI`, and the standalone virtual LinuxCNC repo as
    submodules for end-to-end CAM → GUI → LinuxCNC testing.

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

Multi-setup planning (second operation `G54` → `G55`, carried in-process stock, soft-jaw
datum transfer), workholding (clamped bar stock `-grip_length..0` in all 2D/3D simulations
and renders, DIN EN 1550 / VDI 3106 centrifugal loss and safety checks), tubes and hexagon
stock, direct STEP B-rep analytic face extraction (`AnalyticFace`), verified ISO
14649-12:2005(E) / -121:2005(E) workingstep Part 21 exchange, and the standalone
`niklasdathe/linuxcnc-lathe-sim` community virtual lathe repository. **Done.**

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
| 3 Tool assemblies with holders | in progress: holder codes per ISO 5608:2012 Tables 3, 5, 6; holder bodies (ISO 5610 symbols) from the code, or measured (Paulimot set, on the seller's photo); drills with their holders (DIN 228-1 / ISO 296 MT0–MT6 chucks & arbors, ISO 15488 / DIN 6499 ER11–ER40 collet holders, turret sleeves & toolpost blocks, `intuicam-tooling::drill_holder`); their convex parts swept in the simulation and in the readback against the standing material, and every sweep against the chuck; both critical. All nine Paulimot tools measured on the photo as straight-edged plan views with steps (parting, threading and boring bars included), with ISO 1832 insert outlines placed by the ISO 5608 κr. The planner keeps the holder off the part and off the material standing behind the tool (its shadow at the holder's trailing clearance), and enters pockets behind a collar on a ramp; what the roughing holder cannot reach there, the finishing tool roughs first (rest roughing), so the finishing cut stays at the allowance. Open: back turning of holder-shadowed pockets with a left-hand tool |
| 4 Machine limits | done for travel, soft limits, `G54` work-zero window, tool-change position, chuck max RPM (`DIN 6350` / `ISO 3442`), LinuxCNC `.ini` / `.tbl` import (`intuicam-tooling::linuxcnc`, `intuicam-nc::limits`, CLI `--machine-ini` with `#INCLUDE` resolution), and 3D turret-index swing / chuck / tailstock clearance (`intuicam-nc::check_program_3d_clearance`): verified differentially against LinuxCNC `bin/inivar`, live headless `uspace` simulation, and independent 3D distance oracles |
| 5–7 | planned (`#6` B-rep analytic interrogation done in `intuicam-io::step::AnalyticFace`) |
| 8 Dimensional verification | done (`intuicam-cam::dimension`, `Job::dimensions`): exact 2D scan-line measurement of remaining material vs ISO 286-1/2 fits, ISO 2768-1 general tolerances, and ISO 14253-1:2017 decision zones (conformance, indeterminate, non-conformance) |
| Phase 2: Spindle torque–speed envelope | done (`SpindleEnvelope`, `MachineProfile::available_power_kw`, `cutting::recommend`): constant torque below base RPM and constant power above via `P = 2π·n·M` (ISO 80000-4) |
| Phase 2: Dynamic cycle time | done (`MachineDynamics`, `LinuxCncIni::axis_dynamics_mm`, `intuicam-nc::timing`): trapezoidal/triangular acceleration limits, circular centripetal cap `√(a·R)`, exact `G96` CSS integral, and spindle ramp; verified differentially against live LinuxCNC `motmod` (1–20 ms agreement across triangular, trapezoidal+arc, and CSS facing cases) |
| Phase 2: Probing (`G38.2`–`G38.5`) | done (`intuicam-nc::probe`: `ProbeKind`, `ProbeSurface`/`ProbeWorld`, `ProbeState`, `simulate_probe`, `WorkpieceZProbe`, `WorkpieceOdProbe`, `ToolSetterProbe`, `evaluate_repeatability`): RS274NGC `G38.2`–`G38.5` contact/loss-of-contact/already-in-state semantics, `#5061`/`#5063`/`#5070` parameter updates in active `G54`/tool offsets (`G7` radial `#5061`), stopping overtravel safety check, and ISO 230-10:2022 `2·s` repeatability; verified differentially against live headless LinuxCNC `uspace` + HAL `comp` probe input across all `G38.2`–`G38.5` outcome combinations |
| Phase 2: 3D machine assembly & clearance | done (`intuicam-geom::distance`: BVH exact 3D mesh distance & 17-axis SAT triangle intersection; `intuicam-tooling::assembly`: `MachineAssembly`, `MachinePose`, `TailstockConfig`, `check_pose`, `check_turret_index`, `min_safe_index_x`; `intuicam-nc::check_program_3d_clearance`): parametric + OCCT/STEP-compatible headstock, 3-jaw chuck phase, tailstock, carriage, cross-slide, and drum/toolpost turret swing checks; verified against closed forms, brute-force O(N·M), and dense barycentric 3D surface-sampling oracles on Haas & ModuLathe |
| Phase 3: Workholding, Tube/Hex & Clamped Stock | done (`intuicam-tooling::workholding`, `intuicam-analysis::stock`, `Workpiece`, all 2D/3D renderers): clamped chuck material (`-grip_length..0`) in all sims & renders, DIN EN 1550 / VDI 3106 centrifugal clamping evaluation, bored soft-jaw profiles, `RoundBar`/`Tube`/`HexBar` (EN 10278) planning & 3D stock meshes |
| Phase 3: Multi-setup (`G54` → `G55`) & STEP-NC | done (`intuicam-cam::multi_setup`, `stepnc.rs`, `intuicam-io::AnalyticFace`, CLI/Project wiring): automatic undercut detection, 180° Pappus-conserving carried in-process stock, bored soft-jaw datum transfer, verified ISO 14649-12:2005(E) & -121:2005(E) Part 21 workingsteps, exact STEP B-rep `AnalyticFace` extraction, and standalone `linuxcnc-lathe-sim` community repo |

## Backlog (the next session starts here)

In order; each item names its reference, as in the phase tables above.

1. ~~Paulimot holders matched to the photo~~ (step 3): done; see the status above.
2. ~~Threads and chamfers picked in the viewer; deburring by default~~: done. In the
   app's Part view a cylinder offers the ISO 261 threads that fit it (coarse first),
   an edge or a conical face a chamfer; every other sharp edge gets a 0.2 mm break
   (ISO 13715 `−0.1 / −0.3`, switchable), applied to the profile before planning
   (`intuicam-analysis::edges`). Verified by closed-form areas and Pappus volumes and
   on the collar shaft's drawing (including fit checks on chamfered and edge-broken
   threaded cylinders).
3. ~~Drills with their holders~~ (Paulimot drills in an MK2 chuck, ER collet holder
   in the tool post and turret): done. `DrillHolder`, `MorseTaper` (DIN 228-1),
   `ErColletSize` (ISO 15488), `AdapterKind`, and `StationMountKind` in
   `intuicam-tooling::drill_holder`; swept in drilling `ConfigSpace`, `verify_with`,
   `intuicam-nc::check`, and the 2D lathe view; verified against DIN 228-1, ISO 15488,
   and a dense 3D surface-sampling oracle.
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
