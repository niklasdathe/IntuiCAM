# Roadmap: from automatic turning CAM to a closed-loop manufacturing system

This answers an outside review of the `claude/practical-einstein-fv0gku` branch, which
proposed a machine digital twin, NC-driven simulation, full collision checks, tool
assemblies, physics, LinuxCNC connection and probing. The direction is right and is
kept. This file says where the plan is changed, in what order the work is done, and,
for every step, **what outside authority it is verified against** (`CLAUDE.md`,
rule 1): a standard, a closed form, a known working implementation compared on the same
input, or trusted published data. A step without one is not done.

## Direction since January 2027: the part at the centre

The [product vision](https://github.com/niklasdathe/IntuiDATHE/blob/main/docs/vision.md) of all Intui repositories changes what comes first. A job is no longer
the end product: the **part** is, with its requirements, its measured shape and its history, and
programs are made for it as often as needed ([architecture](https://github.com/niklasdathe/IntuiDATHE/blob/main/docs/architecture.md)). The phases below
stay as the record of how the planner was built; **new work follows this table.** Every piece needs
an outside reference as before; it is named in the issue.

![What the record of a part holds, and what exists today](https://raw.githubusercontent.com/niklasdathe/IntuiDATHE/main/docs/images/vision/record.png)

| Vision phase | Here | Builds on |
|---|---|---|
| **1 Prove it** | parts complete in simulation, now 21 of 45 ([#632](https://github.com/niklasdathe/IntuiCAM/issues/632), [#606](https://github.com/niklasdathe/IntuiCAM/issues/606), [#590](https://github.com/niklasdathe/IntuiCAM/issues/590)) | planner, bench |
| | which sizes can be proved, said before the start ([#740](https://github.com/niklasdathe/IntuiCAM/issues/740)) | `compare-scan`, `scan-stops`, report |
| | cut only the place that is too big ([#738](https://github.com/niklasdathe/IntuiCAM/issues/738)) | `rework`, scan decisions |
| | *proved*, *predicted*, *experimental* on every plan ([#746](https://github.com/niklasdathe/IntuiCAM/issues/746)) | cutting data, [#668](https://github.com/niklasdathe/IntuiCAM/issues/668) |
| | straight to the lathe ([#676](https://github.com/niklasdathe/IntuiCAM/issues/676)) | `.intuijob` |
| **2 Change parts** | the file format on paper, with six example parts ([#767](https://github.com/niklasdathe/IntuiCAM/issues/767)), **before any code** | ISO 14649, AP242, QIF |
| | the record: `intui-model` ([#735](https://github.com/niklasdathe/IntuiCAM/issues/735)), **first, the others build on it** | `Job`, `ScannedPart`, `Rework` |
| | surfaces keep their identity ([#754](https://github.com/niklasdathe/IntuiCAM/issues/754)), program lines know their surface ([#755](https://github.com/niklasdathe/IntuiCAM/issues/755)) | `Feature`, `intuicam-nc`, `.intuijob` |
| | requirements ([#736](https://github.com/niklasdathe/IntuiCAM/issues/736)) and measured sizes ([#759](https://github.com/niklasdathe/IntuiCAM/issues/759)) belong to a surface | PMI, fits, gouge check, `scan` |
| | the `.intui` file ([#757](https://github.com/niklasdathe/IntuiCAM/issues/757)), editable profile and templates ([#758](https://github.com/niklasdathe/IntuiCAM/issues/758)) | `.intuicam`, `revolved_section_step` |
| | pick a surface and see everything ([#761](https://github.com/niklasdathe/IntuiCAM/issues/761)), change its size ([#762](https://github.com/niklasdathe/IntuiCAM/issues/762)), names from SolidCraft ([#760](https://github.com/niklasdathe/IntuiCAM/issues/760)) | the rows above |
| | STEP-NC: right values ([#756](https://github.com/niklasdathe/IntuiCAM/issues/756)), then real surfaces ([#763](https://github.com/niklasdathe/IntuiCAM/issues/763)) | `stepnc.rs` |
| | find a part again after it was out ([#741](https://github.com/niklasdathe/IntuiCAM/issues/741)) | `scan_part`, `multi_setup` |
| | relative changes and *cut here* ([#743](https://github.com/niklasdathe/IntuiCAM/issues/743)), clean up a face ([#742](https://github.com/niklasdathe/IntuiCAM/issues/742)), copy ([#744](https://github.com/niklasdathe/IntuiCAM/issues/744)) | backlog 15 |
| **3 Whole parts** | fits by purpose and to a measured partner ([#737](https://github.com/niklasdathe/IntuiCAM/issues/737)) | `fits`, ISO 286 |
| | measure between roughing and finishing ([#739](https://github.com/niklasdathe/IntuiCAM/issues/739)) | part-off as a program of its own |
| | smallest change that makes a part possible ([#747](https://github.com/niklasdathe/IntuiCAM/issues/747)) | findings, missing tool |
| **4 Looks after itself** | what this lathe can hold ([#745](https://github.com/niklasdathe/IntuiCAM/issues/745)), go on from what is left ([#749](https://github.com/niklasdathe/IntuiCAM/issues/749)), bars and offcuts ([#748](https://github.com/niklasdathe/IntuiCAM/issues/748)), plain words ([#750](https://github.com/niklasdathe/IntuiCAM/issues/750)) | |

**The shared model** has its own order of work in four stages, with the files split so that threads do
not meet: [IntuiDATHE #48](https://github.com/niklasdathe/IntuiDATHE/issues/48). It ends in one test that takes the collar shaft
from drawing to measured size ([#764](https://github.com/niklasdathe/IntuiCAM/issues/764)). Reading STEP-NC and AP238 wait for their new editions ([#765](https://github.com/niklasdathe/IntuiCAM/issues/765)).

![Each program line and the surface it leaves, prototype](https://raw.githubusercontent.com/niklasdathe/IntuiDATHE/main/docs/images/model/surface-to-line.png)

**Later than this:** threads as real geometry (backlog 5, [#627](https://github.com/niklasdathe/IntuiCAM/issues/627)), lifelike playback
(backlog 13), the phone app (backlog 11, [#629](https://github.com/niklasdathe/IntuiCAM/issues/629)), cutting physics at slider speed (backlog 14,
[#628](https://github.com/niklasdathe/IntuiCAM/issues/628)) beyond what the planner already uses, and more machines of other makers. They stay
open and bring a finished real part less close than measuring, holding and correcting.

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
  deflection model that has never met a measured value is an opinion. Amended
  2026-12-14 (owner): the cutting physics is built now, checked against published
  references, and shown as a prediction that never blocks a program until it has met
  measurements on the owner's machine (backlog 14).
- **Four-repository ecosystem split**:
  - **IntuiCAM** (proprietary, pure Rust): host-independent CAM core, 2D/3D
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
| 7 | **Rest machining**, **stepped-bore planning** (multi-diameter drilling, depth-dependent boring-bar access and internal rest machining) and **back turning** (left-hand tools). Prioritise stepped bores immediately after step 3's drill assemblies; see backlog 3a. | Closed-form corner areas and stepped-cylinder/conical-tip volumes; manufacturer minimum-bore and reach data; posted-program readback and LinuxCNC differential motion checks; LinuxCNC G71 type II on pocketed profiles. |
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

Planned in detail as backlog 14, [`docs/plans/cutting-physics.md`](plans/cutting-physics.md).
Local engagement and three-component forces (Kienzle `kc1.1`/`mc`, published tables
with edition and page), spindle and feed-axis load, workpiece and boring-bar
deflection (Euler–Bernoulli closed forms: `δ = F·L³/(3·E·I)` cantilever,
`F·L³/(48·E·I)` simply supported), single-degree-of-freedom stability lobes (Tlusty,
Altintas closed form), tool life (Taylor, published constants), and chip morphology,
chip-breaking and evacuation risk with automatic chip-aware planning (see
[chip control](plans/chip-control.md)). Each model is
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
| 3 Tool assemblies with holders | in progress: holder codes per ISO 5608:2012 Tables 3, 5, 6; holder bodies (ISO 5610 symbols) from the code, or measured (Paulimot set, on the seller's photo); drills with their holders (DIN 228-1 / ISO 296 MT0–MT6 chucks & arbors, ISO 15488 / DIN 6499 ER11–ER40 collet holders, turret sleeves & toolpost blocks, `intuicam-tooling::drill_holder`); their convex parts swept in the simulation and in the readback against the standing material, and every sweep against the chuck; both critical. All nine Paulimot tools measured on the photo as straight-edged plan views with steps (parting, threading and boring bars included), with ISO 1832 insert outlines placed by the ISO 5608 κr. The planner keeps the holder off the part and off the material standing behind the tool (its shadow at the holder's trailing clearance), and enters pockets behind a collar on a ramp; what the roughing holder cannot reach there, the finishing tool roughs first (rest roughing), so the finishing cut stays at the allowance. Back turning (`intuicam-cam::back`, `OperationKind::BackTurning`): what right-hand tools leave on faces towards the chuck (the trailing-edge wedge, or a pocket their holder cannot enter) is cut by the library's left-hand holder (ISO 5608 hand L) feeding towards the tailstock, down to the nose corner `r²(1 − π/4)`; where its holder trails into the bar left for the chuck, the planner turns that bar down to the part's back radius over a longer stretch (`Workpiece::back_relief`, up to 2 mm of full bar before the jaws) and plans again, and otherwise finishes the part of the contour it reaches; what is still out of reach is reported as incomplete (#199). LinuxCNC orientation 1 for its tip, per `latheorigin_x/z` in LinuxCNC's `interp_queue.cc` |
| 4 Machine limits | done for travel, soft limits, `G54` work-zero window, tool-change position, chuck max RPM (`DIN 6350` / `ISO 3442`), LinuxCNC `.ini` / `.tbl` import (`intuicam-tooling::linuxcnc`, `intuicam-nc::limits`, CLI `--machine-ini` with `#INCLUDE` resolution), and 3D turret-index swing / chuck / tailstock clearance (`intuicam-nc::check_program_3d_clearance`): verified differentially against LinuxCNC `bin/inivar`, live headless `uspace` simulation, and independent 3D distance oracles |
| 5 Editable operations | done for the planned items: per-operation overrides of tool, vc, fn, ap, on/off and the finishing allowance for facing, turning, drilling, boring, grooving, threading and parting (`intuicam-cam::overrides`, `Settings::overrides`, app Edit panel); every edit re-plans, re-simulates, re-posts and reads the program back. Verified against LinuxCNC's recorded G71 cycle and `Ra = f²/(32·rε)`. Roughing strategy (`PlanOverrides::roughing`, app Edit panel): longitudinal (G71 pattern, default) or transverse (G72 pattern, `ops::rough_face`: the G71 generator in the transposed configuration space), verified against LinuxCNC's recorded G72 cycle; transverse passes stop where the holder meets the part or the stock earlier passes left standing (`standing::Standing`, #251; checked against the simulated swept holder envelope: safe, and tight to 0.1 mm); STEP-NC writes the strategy's feed direction. Feed limit `fn ≤ 0.8·rε` per ISO 3685:1993 7.2 Table 3. Second setup has its own overrides (`Settings::op2_overrides`). Drilling and boring overrides sit on the stepped-bore planner: `vc`/`fn` apply to every drill of a stepped bore, a drill `tool_id` is preferred where the planner can choose (else an incomplete finding and the planner's drill), a boring bar must still pass the library's minimum bore and its envelope (else an incomplete finding and the planner's bar), drilling left out leaves the bore reported as not machined. App editor for the second setup: a Setup 1 / Setup 2 switch in the Operations panel when the part needs one (`needs_second_setup`), setup 2's operations and toolpaths from the cached `Job::setups` stage, and the Edit panel writing `Settings::op2_overrides`. Open: G-code export of setup 2 from the app (the CLI writes both); a contour-parallel strategy (no LinuxCNC cycle to compare with; Fanuc G73 is unverified) |
| 6 | partly done: exact geometry kept. `analyze_with_faces` builds the turning profile from the B-rep section (lines, true arcs; corners exactly at piece ends; mesh profile as fallback with a warning naming faces or disagreement beyond 2.5 µm); `PartAnalysis.exact` keeps pieces with their face indices; `Project` format 2 stores `exact_faces` and PMI `callouts` (format 1 still opens); CLI and app pass the faces; PMI callouts are linked to their `ADVANCED_FACE`s (`dimensional_size.applies_to` → `shape_aspect` ← `geometric_item_specific_usage`, composite aspects through `shape_aspect_relationship`), the STEP face found in the B-rep by its vertices (solidcore keeps no entity id per face), and a linked fit (`FitRequest::from_linked_callouts`) applies to that face's section piece z-range only, diameter matching staying the fallback for unlinked callouts (one-body files). Surfaces of revolution (`SURFACE_OF_REVOLUTION`) about the part axis give their section from the swept curve itself: a line or degree-1 B-spline exactly, a (rational) B-spline as chords within 0.5 µm (`ExactSurface::Revolution`, `Generatrix`, de Boor), a circle in a meridian plane as a torus or sphere; checked against Open CASCADE-written parts, their Open CASCADE sections and closed-form volumes. Files of several bodies: exact faces are numbered across the bodies (`intuicam_io::step::exact_faces`, `ExactFace::body`) and PMI links use that numbering; where bodies touch, their coinciding plane/cylinder sections cancel by parity (`ExactSection::contacts`), the mesh profile counts the two end faces at a contact as two axis crossings, and the touching faces are not reported as unturnable surface; checked on the collar shaft cut into three touching solids by Open CASCADE (same plan as the one-body file, closed-form volume). NIST MBE PMI test models (AP242, fetched by CI): test case 10's three `Ø3.5 G6` holes read as NIST's drawing gives them from two writers' files, also where the class is written whole (`'G6'`), each linked to its hole's cylinder faces (`intuicam-io/tests/nist_pmi.rs`). Sizes with explicit limits (± and limit dimensions, 182 in NIST's files) are read with their face links, machined to the middle of their zone and judged by their equivalent IT grade (#355). AP242 tessellated solids (`triangulated_face`, `complex_triangulated_face` strips and fans; `intuicam-io::tessellated`) are read as a mesh without exact faces: NIST's tessellated FTC 8 closes watertight and matches its B-rep file in box and volume (7·10⁻⁴). All 17 AP242 NIST files read their main solids and link PMI (#356, #359). Open: other freeform faces (B-spline surfaces, blends, sweeps) |
| 7 | partly done: `#6` B-rep analytic interrogation in `intuicam-io::step::AnalyticFace`; backlog 3a increment 1 (`intuicam-cam::bore`, `plan.rs`): bore intervals, a larger-then-smaller drill sequence (Sandvik step-drilling rule incl. point angle), the bar limited to the enlarged hole's full-diameter depth, parting that reaches only the wall of a drilled-through bore, per-interval residual findings. Increment 2: per-section boring-bar envelopes, internal rest boring, station findings, drilled-hole capability, Sample 2 acceptance (see backlog 3a). LinuxCNC differential run of the stepped drilling in live LinuxCNC. Remaining: real grooving/parting tools |
| 8 Dimensional verification | done (`intuicam-cam::dimension`, `Job::dimensions`): exact 2D scan-line measurement of remaining material vs ISO 286-1/2 fits, ISO 2768-1 general tolerances, and ISO 14253-1:2017 decision zones (conformance, indeterminate, non-conformance) |
| Phase 2: Spindle torque–speed envelope | done (`SpindleEnvelope`, `MachineProfile::available_power_kw`, `cutting::recommend`): constant torque below base RPM and constant power above via `P = 2π·n·M` (ISO 80000-4) |
| Phase 2: Dynamic cycle time | done (`MachineDynamics`, `LinuxCncIni::axis_dynamics_mm`, `intuicam-nc::timing`): trapezoidal/triangular acceleration limits, circular centripetal cap `√(a·R)`, exact `G96` CSS integral, and spindle ramp; verified differentially against live LinuxCNC `motmod` (1–20 ms agreement across triangular, trapezoidal+arc, and CSS facing cases) |
| Phase 2: Probing (`G38.2`–`G38.5`) | done (`intuicam-nc::probe`: `ProbeKind`, `ProbeSurface`/`ProbeWorld`, `ProbeState`, `simulate_probe`, `WorkpieceZProbe`, `WorkpieceOdProbe`, `ToolSetterProbe`, `evaluate_repeatability`): RS274NGC `G38.2`–`G38.5` contact/loss-of-contact/already-in-state semantics, `#5061`/`#5063`/`#5070` parameter updates in active `G54`/tool offsets (`G7` radial `#5061`), stopping overtravel safety check, and ISO 230-10:2022 `2·s` repeatability; verified differentially against live headless LinuxCNC `uspace` + HAL `comp` probe input across all `G38.2`–`G38.5` outcome combinations |
| Phase 2: 3D machine assembly & clearance | done (`intuicam-geom::distance`: BVH exact 3D mesh distance & 17-axis SAT triangle intersection; `intuicam-tooling::assembly`: `MachineAssembly`, `MachinePose`, `TailstockConfig`, `check_pose`, `check_turret_index`, `min_safe_index_x`; `intuicam-nc::check_program_3d_clearance`): parametric + OCCT/STEP-compatible headstock, 3-jaw chuck phase, tailstock, carriage, cross-slide, and drum/toolpost turret swing checks; verified against closed forms, brute-force O(N·M), and dense barycentric 3D surface-sampling oracles on Haas & ModuLathe |
| Phase 3: Workholding, Tube/Hex & Clamped Stock | done (`intuicam-tooling::workholding`, `intuicam-analysis::stock`, `Workpiece`, all 2D/3D renderers): clamped chuck material (`-grip_length..0`) in all sims & renders, DIN EN 1550 / VDI 3106 centrifugal clamping evaluation, bored soft-jaw profiles, `RoundBar`/`Tube`/`HexBar` (EN 10278) planning & 3D stock meshes |
| Phase 3: Multi-setup (`G54` → `G55`) & STEP-NC | done (`intuicam-cam::multi_setup`, `stepnc.rs`, `intuicam-io::AnalyticFace`, CLI/Project wiring): automatic undercut detection, 180° Pappus-conserving carried in-process stock, bored soft-jaw datum transfer, verified ISO 14649-12:2005(E) & -121:2005(E) Part 21 workingsteps, exact STEP B-rep `AnalyticFace` extraction, and standalone `linuxcnc-lathe-sim` community repo |
| Job hand-off to IntuiGUI | done ([`job-handoff.md`](job-handoff.md)): an `.intuijob` file beside the programs (`intui_model::Job`, version 3) with each program's SHA-256 (FIPS 180-4), every plan, readback and setup finding, and which line finishes which surface, worked out from the program read back ([#755](https://github.com/niklasdathe/IntuiCAM/issues/755)); blocks exactly what the release gate refuses (`intuicam-project` `tests/handoff.rs`) |
| Backlog 7: Releases | in progress: `ci.yml` runs fast checks (fmt, clippy `-D warnings`, Linux tests, wasm core) on every push and the full suite (tests on 3 OSes, web app, plugin, LinuxCNC) on main, pull requests and manual runs; `release.yml` builds native packages (Windows, macOS universal, Linux) for main, `v*` tags (published as a prerelease) and manual runs |

## Backlog (the next session starts here)

In order; each item names its reference, as in the phase tables above.

1. ~~Paulimot holders matched to the photo~~ (step 3): done; see the status above.
2. ~~Threads and chamfers picked in the viewer; deburring by default~~: done. In the
   app's Part view a cylinder offers the ISO 261 threads that fit it (coarse first),
   an edge or a conical face a chamfer; every other sharp edge gets a 0.2 mm break
   (ISO 13715 `−0.1 / −0.3`, switchable), applied to the profile before planning
   (`intuicam-analysis::edges`). Verified by closed-form areas and Pappus volumes and
   on the collar shaft's drawing (including fit checks on chamfered and edge-broken
   threaded cylinders). Roundovers next to chamfers: an edge or a conical face also
   offers a radius `R` (ISO 129-1 notation; ISO 13715 counts a dimensioned radius as
   a defined edge), an arc tangent to both faces, in the app, the CLI (`--round`)
   and the project file; the finishing pass cuts it as one `G02`/`G03` of `R + rε`.
3. ~~Drills with their holders~~ (Paulimot drills in an MK2 chuck, ER collet holder
   in the tool post and turret): done. `DrillHolder`, `MorseTaper` (DIN 228-1),
   `ErColletSize` (ISO 15488), `AdapterKind`, and `StationMountKind` in
   `intuicam-tooling::drill_holder`; swept in drilling `ConfigSpace`, `verify_with`,
   `intuicam-nc::check`, and the 2D lathe view; verified against DIN 228-1, ISO 15488,
   and a dense 3D surface-sampling oracle.
3a. **Stepped bores and internal rest machining** (phase 1 steps 3, 4, 7 and 8):
   next priority after drill assemblies, before the machine geometry work below.
   The DIN 1897 drills are already in the library; this is a planner/access and
   verification task, not just another tool catalogue entry. See the implementation
   plan and acceptance criteria below.
4. **Machines**: the Haas drum turret's geometry from its STEP model (offline, the
   model is not in the repository); the ModuLathe v2 chuck body from the Machineryhouse C202 sheet
   and its jaws measured on a VEVOR 125 model (done); the complete ModuLathe v2 (all 75
   parts of the upstream assembly plus the chuck) as native B-rep with its moving groups,
   each part checked against Open CASCADE's volume and box (done,
   `intuicam-io::machine_model::full`, PR 222); chucks as STEP models with realistic clamping and the shortest bar per
   chuck (step 4 of phase 1).
5. **Threads as real geometry** (helical B-rep, simulated pass by pass, fits dialled
   in): plan in [`docs/plans/brep-threads.md`](plans/brep-threads.md), phases P0–P8.
   Threads are profile features today; the plan builds the threaded solid once per
   thread (stock − solidcore `screw_sweep` of the groove section), simulates every
   `G76`/`G33` pass exactly in 2D in the helical section `(r, ζ = z − P·θ/2π)`, and
   models only the run-in and run-out ends in 3D. Phases: **P0** kernel gate and
   wrapper (unblocked: #220 was a misplaced section in the spike, not a kernel bug; the
   cut matches the helical Pappus volume, `intuicam-io/tests/thread_groove.rs`); **P1** nominal threaded solids
   (ISO 68-1, DIN 13-1 root, ISO 965 deviations); **P2** threads from STEP, modelled
   and cosmetic (CAx-IF recommended practices); **P3** pass-by-pass simulation (checked
   against LinuxCNC's recorded `G76` expansions); **P4** in-process B-rep with thread
   ends; **P5** fit targets and offsets (per-thread `d2` target, `Δd2 = 2·Δr` posted
   through `G76 K`, three-wire `M = d2 − 0.866025·P + 3·w` with `w = 0.57735·P`,
   per-thread override key and measurement history); **P6** ISO 261 / ISO 965-1 /
   ISO 965-2 tolerance check with the owner's licensed values (values only, not
   committed); **P7** rendering; **P8** bench checks (`thread-brep-valid`, `thread-d2`,
   `thread-end`, `thread-mate`). Order: P0 → P1 → P3 → P4 → P5 → P8; P2 beside P3; P6
   after P1; P7 after P4. Every phase names its outside reference in the plan.
6. **Bench**: P1 seed corpus and CI subset **done** (`tests/reference/bench/corpus.json`:
   generic, Paulimot and unmakeable profiles, ISO 261 threads with DIN 76-1 undercuts;
   the CI profiles are a ratchet whose known failures are listed in every report, as CI
   warnings and in the job summary); P2 back-simulated G-code with holders and chuck
   **done** (`readback-*`, `holder-collision-*`, `chuck-collision-*`, `travel-*` per
   dialect, `intuicam-bench render`). An undercut no blade reaches under its shoulder is
   left uncut with an Incomplete finding, the thread's run-out stopping short of it (#207).
   Open from the known failures: the measured Paulimot blade (or a longer one) for small
   thread undercuts, minimum-wall and slenderness guards, a
   groove no blade fits refused. P3 size against ISO 2768 and ISO 286, Ra from the
   simulated feed marks **done** (`removal`, `fit`, `finish*`); P4 forces, power, chuck
   torque and bending **done** (`chips`, `power`, `chuck-torque`, `deflection`,
   `intuicam-bench render --process`). The planner answers their
   findings: the front face is finished (#445), groove floors get a dwell and a sweep
   (#446), the finishing feed drops in front of shoulders (#447), feed marks stand
   centred in a fit's zone (#448), a blind hole's cone gets a dwell (#450), and
   a cylinder that can bend out of its fit is reported (#449). P5 real parts **done**:
   45 parts fetched by `scripts/fetch_real_parts.py`, measured by Open CASCADE, run by
   `intuicam-bench real` (`tests/reference/parts/`); 18 are made completely in the
   simulation, 2 are refused, none fails, the rest is recorded with its reason (#544, #545, #546). P6 order of work **done**: eight rules
   and the fewest tool changes on every plan (`order-*`), Kendall's τ against published
   programs (`intuicam-bench order`, `tests/reference/order/`). Every plan takes the
   fewest tool changes its order rules allow (#525), and no turning cut asks more of the
   spindle than it stands: the pass slows down to the spindle's base speed or ramps in
   (#524, #547). A ring-shaped recess in the front face is
   cut with a face grooving tool, or the plan names the one to get (#528);
   a recorded LinuxCNC run follows the path (#571). A neck
   behind a collar is finished with a neutral tool where that saves the second setup
   (#558). Thin parts get lighter cuts, a roughing pass that would snap one is refused,
   and a bar that already has the finished diameter keeps its surface (#556). Pins too
   thin even for that are turned in short sections out of thicker bar, each finished
   beside the full bar (#578). A new part is planned both ways round, and the end that
   leaves less undone goes in front, so a bore that widens behind its mouth is bored from
   its wide end (#605). Open: the bores in #606, the two parts in #590 and programs by
   turners at the machine.
7. **Releases**: a native build offered for download (Windows, macOS, Linux) beside
   the web build; CI green on every push (`fmt`, `clippy -D warnings`, tests, wasm
   build).

8. **Performance** (in progress, steps 1–3 done 2026-12-12): the whole application feels
   fast and responsive and handles large and complex inputs. A measured, methodical
   programme, not ad-hoc tuning; see backlog 8 below. Method, results and budgets in
   [`docs/perf/`](perf/methodology.md): `intuicam plan --timings`, `intuicam-perf`.
   Largest measured costs: analysis of large meshes, the read-back check's double
   re-simulation, B-rep construction in the STEP reader, the post.

9. **Closed-loop verified machining** (in progress, C0–C2 done 2026-12-11/12, C3 to C5 done 2026-12-12; `intuicam verify` gives one verdict): STEP in, plan, post, run the program
   on the full ModuLathe v2 in the virtual LinuxCNC, record the servo-rate trajectory,
   cut the part from it, check every collision against the full B-rep assembly (chuck,
   toolpost, slides, tailstock), and compare the cut part with the B-rep and its PMI
   tolerances, ending in one verdict that feeds the release gate. Plan in
   [`docs/plans/closed-loop-verification.md`](plans/closed-loop-verification.md),
   phases C0–C7 with a gate each: trace within LinuxCNC's canonical path and `G64 P`
   (C0), twin poses equal to Vismach (C1), trace removal equal to the readback removal
   and Pappus (C2), a sabotage corpus 100 % caught and Open CASCADE distances (C3), ISO
   286-2 / ISO 14253-1 decisions on deliberate offsets (C4), CLI/bench/CI verdict (C5),
   threads with backlog 5 (C6), the real machine with phase 5 (C7). About 15 sessions to
   C5. Overlaps backlog 5 (C6) and backlog 8 (the loop is a main performance case).

10. **Technical drawings to ISO / DIN** (D0 sheet and D1 view built, `intuicam-drawing`): export a drawing of the turned part
   that fully conforms to ISO and DIN (DIN EN ISO adoptions), with dimensions, radii of
   roundovers, chamfers, threads, tolerances, datums, geometric tolerances, surface
   texture and edge conditions, derived from the exact B-rep section and its AP242 PMI
   (step 6) so drawing and model always agree. Standards: ISO 128-1/-2/-3 (principles,
   lines, views and sections), ISO 129-1 (dimensions and tolerances), ISO 1101 and
   ISO 5459 (geometric tolerances, datums), ISO 13715 (edges), ISO 21920-1 (surface
   texture, successor of ISO 1302), ISO 7200 (title block), ISO 5455 / ISO 5457 (scales,
   sheets), ISO 3098 (lettering), ISO 6410 (threads), ISO 286 / ISO 2768 / ISO 14405-1.
   Plan in [`docs/plans/drawing-export.md`](plans/drawing-export.md), phases D0–D7 with
   a gate each: sheet, title block and lines equal the standards' values (D0); views
   equal Open CASCADE HLR and FreeCAD TechDraw (D1); dimensions rebuild the exact
   section uniquely, nothing overlaps (D2); every AP242 PMI callout on the drawing,
   compared with the NIST MBE PMI drawings (D3); surface and edge symbols (D4); PDF/A,
   DXF, SVG, CLI and app (D5); bench and CI (D6); inspection and operation drawings,
   after backlog 9 C4 (D7). About 10–12 sessions to D6; D2 waits for the roundover work.

11. **Phone app** (proposed, issue #254): IntuiCAM on iOS and Android phones and
   tablets. Starting point: the core and the eframe app already build for
   `wasm32-unknown-unknown` in CI (`web` job, trunk) and the web app is deployed to
   GitHub Pages, so the cheapest first step is that build made installable as a
   progressive web app (manifest, offline cache, touch input). Store packaging after
   that, either the same wasm build in a native web-view shell or eframe built natively
   for Android/iOS; pick by measurement, not by guess. Open questions: a touch layout
   for the Part and lathe views (no hover, small screens); STEP import from the phone's
   files (the browser's file picker works; `rfd` has no native Android/iOS dialog); memory and speed of large meshes on a phone
   (backlog 8 budgets per device class); whether G-code is posted on the phone or only
   viewed; store signing and accounts. **Reference:** no ISO standard governs app
   packaging; the platform rules (W3C Web App Manifest, Apple App Store and Google Play
   guidelines) are the authority, and the phone build must post byte-identical programs
   to the desktop build on the bench corpus (rule 1, known working implementation).

12. **Illustrated tips on every setting** (proposed): each setting in the app gets a
   tip card with a sentence on what it does and a simple drawing of its effect (two
   values side by side), so that a newcomer can work out a control without leaving the
   window. The drawings are computed by IntuiCAM itself: the planner on a built-in
   example part (or on your part), closed forms where the setting is a formula
   (`Ra ≈ f²/(32·rε)`, ISO 13715 breaks, ISO 286 zones), and posted G-code for the post
   settings, so they always show what the setting really does. New host-independent
   crate `intuicam-tips` (texts, the list of tips, vector illustrations, SVG), drawn in
   egui by `intuicam-view::tips` in the shared theme; IntuiGUI uses the same crate. Every
   setting goes through one helper that attaches its tip, and a test fails on a setting
   without one. Card behaviour per WCAG 2.2 SC 1.4.13 (hover, focus, `Esc`); own text and
   drawings, nothing taken from other CAM programs. All 31 current settings, their
   drawings and the phases T0–T7 in [`docs/plans/setting-tips.md`](plans/setting-tips.md);
   each drawing is tested against its reference (planner output, closed form, ISO table,
   LinuxCNC readback), the wording by a small ISO 9241-11 usability test.
13. **Machining playback on the machine, in 2D and 3D** (proposed): run the whole job
   in the app, not only scrub one operation's path: play, pause, speed up and slow down
   (×0.1 to ×100, 100 % real time by default), step by block or operation, seek on a
   time bar, with on-screen controls and keyboard shortcuts (`Space`, `+`/`-`, arrows,
   `V` for the 2D/3D switch). 2D is the lathe view with the material removed as the tool
   cuts; 3D is the ModuLathe v2 assembly with slides, spindle and in-process stock moving
   to the same pose, on one clock. Time comes from a timeline built in the core from the
   read-back program and `intuicam-nc::timing`; a recorded LinuxCNC run can be played
   instead. Reuses the closed-loop parts (backlog 9: twin poses C1, trace removal C2,
   collisions C3, verify findings C5). **Reference:** closed-form kinematics and
   `estimate_cycle_time` for the timeline, recorded LinuxCNC traces for line timing
   (output only), the readback simulation and Pappus for the material, C1 twin poses
   for 3D, WCAG 2.2 SC 2.1.1 / 2.2.2 and ISO 9241-110 for the controls, ISO/IEC 18035
   symbols (unverified). Plan in [`docs/plans/machining-playback.md`](plans/machining-playback.md),
   phases P0–P6; about 5–7 sessions to P4.

14. **Cutting physics at slider speed** (proposed): predict what happens at the tool
   tip along the real toolpath: chip section per move from the in-process stock,
   Kienzle forces on the nose and edge, spindle power and axis thrust against the
   machine, workpiece and holder deflection as a diameter error against the ISO 286
   zone, surface finish, chatter (stability lobes with the cut as a dot), tool life and
   chip control (insert-specific operating maps, calibrated chip form and length,
   bird's-nest/evacuation risk, automated constrained optimisation, digital-twin
   chip visualization and optional spindle-synchronised chip interruption).
   The [chip-control plan](plans/chip-control.md) records the owner's requirements,
   commercial/academic survey, published experiments, feasibility boundaries and
   milestones C0–C6. Start C0–C1 after P0/P1 rather than waiting until P6; C2 follows
   relevant constraints, C3–C5 extend P6, C6 starts with first cuts and continues
   into P7/Phase 5. Survey of VERICUT Force, Third Wave, CutPro, MetalMax and the
   calculators, the models, the latency tiers (Tier 0 ≤ 5 ms inside the edit, physics-only
   sliders at 60 fps) and phases P0–P7 in
   [`docs/plans/cutting-physics.md`](plans/cutting-physics.md). New host-independent crate
   `intuicam-physics`; detailed FEM/meshfree chip formation stays out of the shipped
   interactive path, but may be used offline as an independent calibration reference. Predictions are labelled as such and
   physics findings stay `quality` until calibrated on the owner's lathe.

15. **Plan from a scanned part** (first step built, owner's idea, 2026-12-21, #411; see
   [`rework.md`](rework.md)): diameters, grooves, tapers and chamfers are read from a scan;
   a diameter can be made smaller or brought to a fit, a groove or a chamfer added and a
   shoulder moved, cutting only the difference; new edges are broken. The bore has to be
   stated and the wall over it is checked; flats, hexagons and keyways are recognised and
   left alone. Verified on a simulated scan and on LinuxCNC. Radii are read as arcs.
   The part can also be shortened, its edges rounded, a fillet left at a shoulder and an
   outside thread cut (#494). The plan: the planning
   side of "scan, edit, machine" (IntuiGUI backlog 8, IntuiGUI #67, its
   [`docs/roadmap.md`](https://github.com/niklasdathe/IntuiGUI/blob/main/docs/roadmap.md)):
   an existing part is clamped, scanned by IntuiSCAN, its real features are edited in
   IntuiGUI, and the result is machined. IntuiCAM provides three parts, host-independent:
   (a) **features from a profile**: fit cylinders, cones, arcs, shoulders, grooves and
   chamfers to `profile-v1.json`, each with its measured size and uncertainty; flagged or
   unseen regions stay unknown; (b) **scanned stock**: the part as it is instead of a bar,
   the largest measured radius for collisions and the smallest for whether an edit still
   has material to cut; (c) **planning the difference** between the scanned and the edited
   contour, with the usual simulation, readback and release gate. Builds on the profile
   reader and `compare-scan` (#405) and rest machining (step 7). The outside only: bores
   and the clamped length come from the operator or a probe. **Reference:** IntuiSCAN's
   end-to-end simulation of parts with a known contour for the fit, Pappus for the
   removed volume, ISO 286 for fits, ISO 14253-1 for the check by a second scan, LinuxCNC
   on the virtual lathe for the program.

### Backlog 3a — Stepped bores and internal rest machining

**Observed failure and root cause.** In the web app with the extended Paulimot
library (`paulimot-12mm-drills`), Sample 1 (`collar_shaft`) now selects the
Ø12 DIN 1897 drill and its holder; the screenshot reports about 0.067 mm² of
material left, but parting remains incomplete. Sample 2 (`threaded_sleeve`)
reports that no drill opens the Ø16 bore, no internal grooving blade fits the
3 mm groove at z = −16, and no parting tool reaches the centre. This is despite
having Ø16 and Ø18 drill assemblies in the library.

The sample's nominal analytic section (`intuicam-cam::samples::threaded_sleeve_section`)
has a Ø36 outer diameter, a Ø16 through bore, a larger front bore of
(D_1 = 24 - 1.25\sqrt{3}/2 \cdot 1.5 \approx 22.376 mm for M24×1.5,
and a Ø24.5 relief groove from z = −16 to −19 mm; overall length is 30 mm.
The actual planning profile may also have edge breaks and fit allowances.
In `intuicam-cam::plan`, `min_bore_radius` collapses the entire bore to a
single diameter; the drill selector accepts an exact diameter only for a
plain or mouth-chamfered bore, or a smaller drill leaving at least 0.5 mm
radially and admitting a boring bar. It records only one `bore_from` radius
and one optional axial limit. The Ø16 through section is therefore rejected
for this stepped part even though a matching drill exists, and the Ø18 drill
cannot be used locally. The SWUCR1012J06 (Paulimot article 2285, WCMT06T304)
requires a minimum Ø17 entry bore, not the previously assumed Ø14. Never
relax that minimum to make a plan succeed. Also, the planner currently sets
the holder parts to an empty vector for internal operations, so a minimum-bore
test alone does not establish full boring-bar clearance.

**Reference implementation sequence for Sample 2 (candidate, not a released
machining program):**

1. Face and establish the front datum. Drill Ø16 through the intended part
   length, including only the breakthrough needed for the full cutting diameter,
   while respecting remnant stock, chuck, grip and axial travel.
2. Enlarge the front section with the Ø18 DIN 1897 drill, stopping at a
   depth derived from the actual protected profile and the 118° drill-point
   envelope. Never drill Ø18 through the rear Ø16 passage. A cone may extend
   into already removed material, but the cutting envelope must not gouge
   the shoulder or the protected Ø16 wall.
3. Rough and finish bore the larger front section with the existing
   SWUCR1012J06, leaving the requested finishing allowance and preserving the
   Ø16 section. Enter and retract only through the cleared Ø18 region; validate
   the full bar/insert envelope at every position. No smaller boring bar is
   needed merely to enlarge this accessible front section. A smaller bar is
   still needed where the final geometry/tolerance requires turning inside a
   bore smaller than Ø17.
4. Cut the internal relief with a verified internal grooving tool that reaches
   the 3 mm width, depth and axial location. Add the thread if the user requests
   it and a suitable threading tool fits; do not infer a thread from a sample
   name alone. Check parting separately against the actual remaining annular
   wall and blade reach (a through bore does not require cutting solid material
   to the spindle centre). If tooling or reach is insufficient, report the
   precise unfinished feature; never silently mark the part complete.

The drill-first sequence is a candidate for this geometry, not a universal rule:
check the drill manufacturer's guidance for enlarging an existing hole,
centering, chip evacuation, feed and required rigidity. A large twist drill
following a nearly full-size pilot can grab or chatter; allow alternative
order (larger shallow hole first, then smaller through drill where safe) or
a suitable smaller boring bar/counterbore tool. The planner must select a
verified feasible sequence, not assume a particular drill order is safe.

**Implementation order and dependencies.**

- **3a.1 — Feature and stock representation:** derive axial bore intervals and
  shoulders from the protected profile (including chamfers, blind bottoms,
  through holes and grooves). Track evolving internal stock as a section or
  interval-dependent cleared radius, not one global `bore_from`. Reuse the
  existing two-axis geometry/configuration-space machinery; do not require
  B-rep or full 3D simulation for ordinary axisymmetric cutting.
- **3a.2 — Tool assemblies/access (step 3):** retain DIN 1897 Ø16 × 58 mm flute
  and Ø18 × 62 mm flute, 118° point, in the ER32 axial holder with the correct
  individual collets (ISO 15488 / DIN 6499). Distinguish cutting diameter,
  shank diameter, flute length, installed gauge length/stickout and actual
  maximum drilling depth; catalogue flute length is not automatically
  measured stickout. Model the entire internal bar, relief, insert and
  adapter; sweep their conservative radial projections with the actual tool
  orientation and offsets. Manufacturer minimum bore, reach and holder
  dimensions are hard constraints. Correctly distinguish tailstock-quill
  drills from indexable turret tools. Tool-library IDs/catalogue numbers
  must not be mistaken for physical station assignments: the expanded
  library already exceeds the generic 12-station turret, so map only mounted
  tools to valid stations and reject incompatible assignments (step 4).
- **3a.3 — Planning (step 7):** enumerate safe drilling depths for each
  candidate diameter using the full cutting and holder envelopes, actual
  in-process stock and protected part; plan multiple drills when needed.
  Choose boring bars by local access along the entire approach, cutting and
  retract paths, not just the minimum final bore. Carry remaining material
  from each operation to the next; rough and finish only reachable sections,
  and rest-machine shoulders with an appropriate tool. (increment: `OperationKind::RestBoring` cuts the nose-radius corner left at internal shoulders with a library bar of smaller nose radius that passes the minimum bore and the envelope check; thicker unreachable sections stay per-interval findings.) Support pre-bored
  tube, blind, through and reverse/second-setup cases without regressing
  single-diameter drilling. Rank feasible sequences by tool changes and
  cycle time only after safety and dimensional constraints pass.
- **3a.4 — Verification and reporting (steps 1, 2, 8):** check each operation
  and independently read back the posted NC against carried stock, part,
  chuck, holders, actual station and machine limits. Report residual stock
  by bore interval, depth and diameter; distinguish no matching drill,
  inadequate clearance, insufficient reach, missing groove/parting tool
  and unsupported strategy. A known collision or gouge is critical; an
  unmachined feature remains explicitly incomplete and cannot be presented
  as a conforming finished part. Assess actual drilling tolerance rather than
  treating nominal tool diameter as proof of physical hole conformance.

**Done so far.** Interval drilling (larger drill to the shoulder, then the
through drill; Sandvik step-drilling rule); boring-bar envelope checked per bore
section (`Tool::boring_bar_parts`, `bar_section_conflict`; Ø17 minimum kept);
internal rest boring (`OperationKind::RestBoring`); internal grooving that travels
only through cleared stock; turret station findings (`station_findings`, DIN ISO
10889-1); drilled-only bores judged by drilled-hole capability
(`apply_drilling_capability`, by each drill's own `ToolKind::Drill::material`: HSS IT12, solid carbide IT9); Sample 2 acceptance test
(`tests/sleeve_acceptance.rs`, grooving and parting tools as test fixtures);
posted-program readback of the stepped drilling (LinuxCNC part skips without
`LINUXCNC_RS274`); the LinuxCNC differential run: live LinuxCNC on the bench lathe runs
the Paulimot-with-drills sleeve and its servo-rate trace puts each drill's tip at the
closed-form depth (`stepped_drilled_sleeve_runs_in_virtual_linuxcnc`).

**Still open.** Real internal grooving and parting tools in the library; the
cone ring left at a shoulder above a passage narrower than Ø17 (needs a smaller
bar or counterbore); the owner's caliper measurements (TODO(measure)); back turning.

**Acceptance tests and outside references (CLAUDE.md rule 1).**

- DIN 1897 manufacturer catalogue dimensions (PTG 218971600, ATORN 11051266),
  Paulimot 2285 minimum entry Ø17, ISO 15488 ER32 clamping range and actual
  holder drawings/measurements. The nut/body split and installed gauge
  lengths in the present ER32 model remain unverified; verify on hardware
  before claiming machine-ready results. Third-party drawings stay out of
  the repository.
- Analytic drill-point height `h = (D/2)/tan(118°/2)`, cylindrical/annular
  removal `V = π·(R² − r²)·L`, cone volume `π·R²·h/3`, and Pappus
  volume for the stepped section. Test safe stop at a shoulder including
  the cone, and reject an over-deep Ø18 plunge into the Ø16 passage.
- Run Sample 2 with the actual Paulimot library and a valid machine/station
  configuration: produce Ø16 and locally bounded Ø18 drilling operations,
  then rough/finish boring with the Ø17-minimum bar (or a separately justified
  feasible alternative); verify the two bore regions and shoulder against
  the analytic section and ISO 14253-1 decision rules. With appropriate
  grooving and parting tools installed, verify the remaining features too.
  Without them, the exact residual features must still be reported.
- Negative cases: Ø18 through the Ø16 section; bar entering an undersized
  hole; blocked entry to a larger cavity behind a narrow mouth; insufficient
  stickout/flute length; chuck and rear stock collision; an invalid station;
  a tight-tolerance bore with no finishing tool. Test that unsafe paths are
  refused and incomplete paths are not claimed as complete.
- Preserve Sample 1's Ø12 drilling, existing holder collision tests and
  exact/plain blind-bore results; add independent posted NC tests against
  LinuxCNC `rs274` canonical motions (motion agreement is not proof of
  material removal). Compare geometric simulation with the analytic stock
  and the independent radial/3D holder oracle. Run native, WASM and lint CI.
  Verify physical cutting behaviour only once the real machine and tool
  manufacturer's limits are available.

**Definition of done:** both simple and stepped bores plan from the same
library without special-casing sample names or lowering tool clearances; every
operation is independently verified against evolving stock and real machine
constraints, bore dimensions and residuals are reported, and CI is green.
Hardware cutting validation remains a separate measured milestone in phase 4.

### Backlog 8 — Performance

**Goal.** Every interaction in the app answers within a budget a person does not
notice, long work never freezes the UI, and large or complex parts (long shafts, many
features, big STEP assemblies, fine threads) are handled without falling over. Each
speed-up is proven by a measurement before and after; a change that cannot show one
is not a performance change.

**Method** (measure, budget, profile, fix, guard):

1. **Instrument.** Timing spans around every pipeline stage: STEP read, tessellation,
   analysis (profile, features, exact faces), planning per operation, simulation,
   post, readback, 3D clearance, rendering per frame. The core stays host-independent
   (no clocks in `intuicam-*` core crates, CLAUDE.md architecture): the front end
   supplies the clock through a small trait or the `tracing` span API, so the same
   spans work native and in wasm (`performance.now()`). The CLI and bench print a stage
   breakdown (`--timings`); the app shows it in a debug panel.
2. **Benchmark corpus.** Reuse the bench corpus (`tests/reference/bench/corpus.json`)
   plus a *scale* set: the samples, the ModuLathe and Haas models, long and slender
   shafts, parts with many grooves and threads, large multi-body STEP files, and
   generated stress cases (profiles with 10³–10⁵ segments). Micro-benchmarks with
   `criterion` for hot kernels (`geo` booleans, BVH distance, G76 expansion,
   tessellation). Fixed inputs and seeds, release builds, median of N runs with spread.
3. **Budgets.** Interactive latency targets taken from published human-factors limits
   (cite the source when filled in; Nielsen's 0.1 s / 1 s / 10 s response-time limits
   are the candidate, marked **unverified** until the source is checked):
   UI frame and viewport orbit within one frame at 60 Hz (≈ 16 ms); an edit in the
   operation panel re-plans, re-simulates and re-posts within 100 ms for the samples
   and within 1 s for the scale set, with progress shown above that; opening a STEP
   file shows the part within 1 s and finishes analysis in the background. Budgets
   per stage are written into the bench as numbers, native and wasm separately.
4. **Profile, then fix.** `cargo flamegraph`/`perf` natively, the browser profiler for
   wasm, allocation counts (`dhat`). Fix the largest measured cost first. Expected
   candidates, to be confirmed by measurement: work that runs on the UI thread (move
   planning and simulation off it: a worker in native, a Web Worker in wasm, results
   applied when ready and stale results dropped); incremental re-planning (cache per
   operation by a hash of its inputs, so an override re-runs only what it affects);
   spatial indices instead of O(N·M) loops; level of detail and mesh caching in the
   viewport; avoiding repeated tessellation and boolean work (threads: one B-rep
   boolean per thread, see backlog 5 and the plan's §5 budget).
5. **Regression tracking.** The bench records stage timings per case in its JSON
   report; CI compares them against a stored baseline with a tolerance (timing noise on
   shared runners is large, so the gate uses deterministic counts where possible, such
   as operation counts, allocations and boolean calls, and wall time only with a wide
   margin) and prints the trend in the job summary. Budget breaches are listed as known
   failures, visible in every report, never hidden. A periodic run on a fixed machine
   gives trustworthy absolute numbers.
6. **Correctness unchanged.** Every optimisation keeps the existing references green
   (LinuxCNC comparisons, closed forms, bench); caches are checked against a cold run.

**Status (2026-12-12, #242).** Steps 1–3 done: `tracing` spans in `intuicam-io`,
`-cam`, `-nc` and `-project`, `intuicam plan --timings`, the `intuicam-perf` harness
and corpus (19 cases), the first run with hypotheses H1–H7 judged
([`docs/perf/results.md`](perf/results.md)) and budgets
([`docs/perf/budgets.md`](perf/budgets.md), `crates/intuicam-perf/budgets.json`).
Next: step 4 on the candidates listed in the results, largest first.
Of step 4, planning and simulation run off the UI thread since 2026-12-22 (#428,
[`docs/web-app.md`](web-app.md)), and part files are read off it on the desktop too
(`intuicam-app::reader`).

**Order.** 1 → 2 → 3 first (no optimisation before the numbers exist), then 4 and 5
together, largest measured cost first. **Reference:** there is no standard for
application latency; the budgets rest on the cited human-factors source above, and
every speed-up is checked differentially against the unoptimised result on the same
input (rule 1, known working implementation: the previous version).

## Validation machines

Two real machines anchor the machine model until the user's own lathe is described:

- **Haas Desktop Lathe**: six-station drum turret indexing about an axis parallel to
  `Z`, 2.5 in chuck, about 70 × 70 mm of travel. Haas's own STEP model (not in the
  repository) is read by IntuiCAM's reader and by Open CASCADE, solid by solid: all
  21 solids, placed by the assembly's product structure, agree in volume and area to
  0.5 %, centroid to 0.05 mm and box to 6 µm. The chuck body and stepped jaws in the
  machine profile hold the model's radial projection. Published figures could not be
  read from here and are marked unverified.
- **Intui lathe** (`intui-lathe`, the owner's own design in `IntuiLATHE`, not built yet):
  100 mm chuck, eight-station turret, StepperOnline A6 servo (1500 W, 4.78 N·m at
  3000 rpm, maker's datasheet; 10 % less for the oil seal, maker's manual) on a 1.5:1
  belt: 6.13 N·m at the spindle up to 2000 rpm, 1.28 kW from there to the chuck's 3500 rpm
  ([chart](images/machines/intui-lathe-spindle.png), `scripts/physics/spindle_motor.py`).
  Assumed: 5 % belt loss, constant power above 2000 rpm, rapids and accelerations.
  Travel is provisional. The motor's 14.34 N·m peak is left out: the overload curve
  allows it for seconds only.
  New parts start on this machine in the app, the command line and the plugin.
- **ModuLathe v2** (MIT): 125 mm chuck, MT5 spindle, 136 mm cross slide, a tool block
  holding one tool, changed by hand. Its README figures are checked against its own
  FreeCAD assembly (MT5 bore Ø44.40 against DIN 228-1's 44.399; 38 mm through hole).
  The chuck is the Ø125 K11-type three-jaw chuck of Machineryhouse sheet C202 (H1 58,
  H 84, bore 30, 3000 rpm, clamping 2.5-40 / 38-110), so the largest bar through the
  spindle is Ø30. It was the default machine until 2026-12-22. Unverified: the start pose (Z 60,
  X 30 in the part frame), 2000 rpm, feeds, the 400 mm Z stroke (at most 440 mm from the 600 mm rails and the
  160 mm carriage).

Open CASCADE is used only offline, as a reference, never in a shipped build.
