# Plan: closed-loop verified machining (STEP in, proven program out)

Status: plan, 2026-12-11. C0 to C5 are done (see "C0 result" … "C5 result" below; C5's bench check and app action are open); C6 onwards are not started. Tracks Niklas's ask: a STEP
file goes in, IntuiCAM plans it and posts G-code, the program runs on the full
ModuLathe v2 in the virtual LinuxCNC (`niklasdathe/linuxcnc-lathe-sim`), the run is
checked for collisions against the real chuck, toolpost and slides, and at the end the
simulated cut part is compared with the model, both the B-rep and its PMI tolerances.
The goal is to show that a program is **safe** (nothing touches what it must not) and
**correct** (the part that comes out is the part that was asked for) before it runs on
the real machine.

```mermaid
flowchart LR
    STEP[STEP AP242<br/>B-rep + PMI] --> PLAN[IntuiCAM plan<br/>+ 2D verify]
    PLAN --> POST[Post G-code<br/>+ readback]
    POST --> LCNC[LinuxCNC uspace<br/>ModuLathe v2 headless]
    LCNC --> TRACE[Servo-rate trace<br/>X, Z, spindle, tool, line]
    TRACE --> STOCK[Material removal<br/>from the trace]
    TRACE --> COLL[Collision check<br/>full B-rep assembly]
    STOCK --> CMP[Part vs model<br/>B-rep deviation + PMI]
    COLL --> VERDICT{Verdict}
    CMP --> VERDICT
    VERDICT -->|safe and correct| REL[Release]
    VERDICT -->|critical| GATE[Release gate<br/>step 1]
```

## 1. What exists today

| Piece | Where | What it gives the loop |
|---|---|---|
| Exact B-rep and PMI (PR 195) | `intuicam-io::{step, pmi}`, `PartAnalysis.exact`, `Project` format 2 | The model side of the final comparison: analytic section pieces with their face indices, PMI callouts linked to `ADVANCED_FACE`s |
| Planner, 2D simulation, dimensional check | `intuicam-cam::{plan, simulate, dimension}` | Exact 2D removal of convex tool outlines; ISO 286 / ISO 2768 zones with ISO 14253-1:2017 decisions |
| Program readback and G-code check (PR 191 and earlier) | `intuicam-nc::{read, check, limits}` | An independent reader of the posted program; holder/chuck sweeps, travel, spindle-off feeds, **axis crossing** (tool reference point past the axis by more than `rε + 0.5 mm` is critical) |
| 3D clearance | `intuicam-geom::distance` (BVH, SAT), `intuicam-tooling::assembly`, `intuicam-nc::check_program_3d_clearance` | Exact mesh distance; turret swing, chuck, tailstock, slides, already verified against brute force and sampled oracles |
| Full ModuLathe v2 B-rep assembly (PR 222) | `intuicam-io::machine_model::full` | 75 upstream parts plus chuck, each within 1 % of Open CASCADE volume and box; moving groups (static, spindle, carriage Z, cross slide X, tailstock); STEP and per-group STL export. Part files are outside the repository (`INTUICAM_MODULATHE_PARTS`) |
| Virtual LinuxCNC (sim PR 9) | `linuxcnc-lathe-sim`: `configs/modulathe_v2/*`, `runner/run_sim.py`, `vismach/models/modulathe_v2/<group>/` | Headless `uspace` runs of a posted program with IntuiCAM's tool table and `G54`; JSON result (errors, soft limits, `M00`, bounds, elapsed); Vismach shows the full 77-part assembly |
| Test bench | `intuicam-bench`, `tests/reference/bench/corpus.json` | Seeded corpus with known failures listed in every report; readback, holder and chuck collision, travel checks per dialect; renders |
| B-rep thread plan | [`brep-threads.md`](brep-threads.md) | Exact helical simulation in the section `(r, ζ = z − P·θ/2π)`; needed before thread faces can be compared (§7) |

What is missing for a closed loop:

1. **The run is not recorded.** `run_sim.py` polls `actual_position` from Python every
   2 ms (not real time) and keeps only the bounds. There is no trajectory to cut or to
   check.
2. **The machine twin is not driven.** The full assembly exists as a static B-rep with
   groups, but nothing binds LinuxCNC's joint positions to the group transforms, and
   the touching pairs of an assembled machine (rail on bed, block on rail) are not
   declared.
3. **Removal and collision run on the plan or on IntuiCAM's own readback**, never on
   what the controller actually commanded (its blending, `G64` tolerance, cycle
   expansion, tool offsets).
4. **The comparison is 2D and size-only.** `dimension.rs` checks sizes against fits and
   general tolerances; there is no face-wise deviation map against the B-rep and no
   check of PMI geometric tolerances.
5. **No single verdict.** Every check reports on its own; nothing says "this program is
   proven for this part on this machine".

## 2. Principles

- **Independent paths, compared.** The plan, IntuiCAM's readback and LinuxCNC's own
  trajectory are three descriptions of the same motion. The loop checks the part
  against the **LinuxCNC trajectory**, and checks that trajectory against the readback.
  Agreement between independent implementations is the reference (CLAUDE.md rule 1,
  item 3). LinuxCNC is GPL and is compared by output only.
- **2D where it is exact, 3D where it is needed** (roadmap, Assessment). Part, bar and
  swept jaws are bodies of revolution, so material removal and tool-versus-workpiece
  contact are exact in the radial projection `(z, √(x² + y²))`. The machine slides,
  toolpost, tailstock and headstock are not, so they are checked in 3D on the full
  assembly.
- **Nominal kinematics first.** Phases C0–C6 simulate a perfect machine. Form and
  position errors that come from deflection, thermal growth or axis errors are out of
  scope until roadmap phase 4 (physics, after measurements) and phase 5 (ISO 230-2,
  ISO 230-3). The report says so, and never claims a geometric tolerance is met where
  the simulation cannot produce a deviation.
- **Nothing hidden.** Every check that cannot run (no LinuxCNC, no part files, thread
  faces not yet simulated) is reported as *not verified*, never as passed. Every bug
  found goes into an issue with a render and its root cause.
- **Repository boundary.** IntuiCAM holds the Rust code and small text fixtures. The
  machine meshes, Vismach model and LinuxCNC configs stay in `linuxcnc-lathe-sim`, which
  CI already fetches at a pinned commit. The part STEP files stay in the project files.

## 3. Phases

Each phase lists what it builds, its **gate** (measurable, against an outside
reference), and a time estimate in focused working sessions (one session ≈ 2–3 hours
including CI). The order is C0 → C1 → C2 → C3 → C4 → C5; C6 runs beside backlog 5; C7
waits for a real machine.

### C0. Record the run (sim repo)

**Build.** A trace recorder in `linuxcnc-lathe-sim`:

- `hal/trace.hal` loads `sampler` + `halsampler` at the servo thread (1 kHz, the
  `SERVO_PERIOD` of the headless ini) on `joint.0.pos-fb`, `joint.1.pos-fb` (X, Z),
  `spindle.0.revs`, `spindle.0.speed-out`, `iocontrol.0.tool-number`,
  `motion.program-line`, `motion.motion-type` and `motion.feed-hold`.
- `runner/run_sim.py --trace out.csv` writes the samples next to the existing JSON;
  the JSON gains `trace_path`, `trace_rows` and the servo period.
- **Path tolerance.** Neither IntuiCAM's posts nor the sim's startup code
  (`RS274NGC_STARTUP_CODE = G21 G18 G90 G40 G80`) set a path control mode, so programs
  run in LinuxCNC's default `G64` without `P`, where the trajectory planner may round
  corners as far as velocity and acceleration need. IntuiCAM's readback assumes the
  exact path. A rough estimate, `v²/a` at a finishing feed of 3.3 mm/s and 500 mm/s²,
  is about 20 µm, the size of an IT7 band at Ø20. C0's first task measures the real
  deviation on the sample programs; if it exceeds 1 µm it is filed as an issue with a
  render and the post emits an explicit tolerance (`G64 P0.001`, or `G61` for finishing
  passes, per the LinuxCNC G-code reference; whether ISO 6983-1 assigns these words is
  **unverified**).
- Long programs: `--feed-override` (already supported, capped by the ini's
  `MAX_FEED_OVERRIDE`) to shorten wall time; the trace stays at servo rate, so it is
  still exact in machine time.

**Gate.**

- Reference: LinuxCNC's own canonical motion (`rs274`, recorded under
  `tests/reference/linuxcnc/`) and the `G64 P` tolerance the program sets. On the sim repo's
  `nc_files/01`–`03` and three IntuiCAM sample programs, every trace sample lies within
  `P + 1 µm` of the canonical path, every canonical end point inside a feed block is
  passed within `P`, and exact-stop points (`G61`, rapid ends) within 1 µm.
- No dropped samples: row count equals elapsed servo periods ± 1 %.
- **Time:** 2 sessions.

**C0 result (2026-12-11).** `linuxcnc-lathe-sim` PR 10: `hal/trace.hal` and
`run_sim.py --trace` record the run (columns as above, `motion.in-position` in place of
`motion.feed-hold`, which is an unconnected input pin in these configs);
`runner/trace_check.py` walks the trace along rs274's canonical calls, guided by
`motion.program-line`. Measured with LinuxCNC f6d2c4e, 100 % feed:

| | Max sample distance from the canonical path | Worst corner miss |
|---|---|---|
| Six programs as posted before #228 (plain `G64`) | 23–25 µm | 25.5 µm |
| Same programs with `G64 P0.001` | 1.07 µm | 1.12 µm (√2·P is the bound for a 90° corner) |
| `G61` (`nc_files/01`) | 0.03 µm | 0.04 µm |

Cycle time with `G64 P0.001`: +0.3 % on the arc-heavy collar shaft (174.1 s against
173.6 s). No dropped samples; row count equals elapsed time / 1 ms within 0.5 %. The
post now writes `G64 P0.001` (`LINUXCNC_PATH_TOLERANCE_MM`, #228) and the reader reports
`path_tolerance_mm`. **Since #467 it writes `G64 P0.0001`:** where an arc meets a line
almost tangentially, LinuxCNC left the path by up to 20 µm despite `P0.001`; with
`P0.0001` it stays within 0.4 µm over 80 such corners (simulated,
`docs/images/issues/467/`). The sim repo replays recorded traces on every push and runs the
live gate on its LinuxCNC job; IntuiCAM's live test checks a posted program's trace
(`posted_program_run_is_recorded_at_the_servo_rate`).

### C1. Drive the twin (IntuiCAM)

**Build.**

- `intuicam-nc::trace::MachineTrace` reads the CSV (host-independent: the front end
  passes the text, the core does no file I/O).
- `MachineKinematics` binds trace values to the full assembly's groups: X → cross slide
  translation, Z → carriage translation, spindle revs → spindle group rotation, tool
  number → the tool assembly in the toolpost. Machine coordinates per the ModuLathe
  headless ini, mapped to the assembly frame by the pose zero agreed in PR 222 / sim
  PR 9 (tool tip at machine zero on the stock face). ISO 841 axes throughout.
- Collision meshes: group meshes from the sim repo's Vismach STLs (pinned fetch, same
  as CI today) or built from the part files (`INTUICAM_MODULATHE_PARTS`), with a
  tessellation cache keyed by part hash (today a full build takes about 4 min; see §6).
- A **contact list**: the pairs that touch by design in an assembled machine (rails on
  bed, carriage blocks on rails, toolpost on cross slide, chuck on spindle flange, jaws
  in chuck), each with its allowed interference band. Parts within one rigid group are
  never checked against each other.

**Gate.**

- Reference: **Vismach** (LinuxCNC's own kinematic viewer, same STLs, same ini). At 20
  poses across the X/Z travel grid, the tool tip and three marked points per moving
  group agree with Vismach's transforms within 0.01 mm. Side-by-side renders
  (IntuiCAM three.js view and Vismach screenshot) at the same poses are attached to the
  PR.
- Reference: the **ini soft limits**. Across the full travel grid (5 mm steps), the
  only zero-distance pairs are the declared contacts; any other pair at zero distance
  inside the soft limits is a geometry or limit bug and gets an issue.
- **Time:** 3 sessions.

**C1 result (2026-12-12).** `intuicam-nc::trace` reads the trace (`MachineTrace`, columns by
header name, dropped samples counted) and `MachineKinematics::MODULATHE_V2_SIM` maps a sample to
the twin's pose (jaw face at machine `Z = -40`, spindle angle `2π · revs`, counter-clockwise
about `+Z`); `machine_model::full::group_motion` moves each group and needs no part files.
Tool number: carried per sample; the twin moves the tool-tip reference point, tool offsets
come with C3.

- **Vismach gate.** The reference is LinuxCNC's own `vismach.py` (f6d2c4e) running the sim's
  scene on a real OpenGL matrix stack (`runner/vismach_poses.py`, sim PR 12). Tool tip and
  three box corners of one part per group, from the Open CASCADE boxes of the manifest on
  IntuiCAM's side and from the STLs on Vismach's: 20 grid poses and 25 rows of a recorded
  trace, worst **2.0 µm** (spindle group, from Vismach's single-precision angle at about 200
  revolutions), all others below 0.03 µm; gate 10 µm (`tests/vismach_twin.rs`). The LinuxCNC CI
  job repeats it on a live trace of a posted program, which reaches 1,355 revolutions: there
  Vismach's `f32` angle is off by 13 µm at the key's corner, so the spindle markers get one
  unit in the last place of the `f32` angle at their radius on top of the 10 µm. Side-by-side renders:
  three.js twin against Vismach at three poses.
- **Contact gate.** The sim's parts (STEP since 2026-12-25) placed by the twin at every 5 mm point of the ini's soft
  limits (and the spindle in 15° steps): mesh distance (`intuicam-geom::prepared_distance`,
  one BVH per part reused across poses) between parts of groups that move against each
  other. 19 designed contacts are declared with their reason
  (`tests/reference/machines/modulathe_v2/contacts.json`). Slides against the spindle group
  and the tailstock are setup-dependent (the operator places the tailstock; a tool must reach
  the chuck), so C3 checks them per program. The first run found the soft limits far outside
  the mechanical travel: slides inside the headstock below `Z -90`, the X nut mount in the X
  screw support from `X +78` (sim issue 11, render there). Sim PR 12 sets X −5…75 and Z −90…310
  from the model's hard stops; the gate then passes with only the declared contacts
  (1,423 poses, 78 s release build; `tests/twin_contacts.rs`, in the LinuxCNC CI job).
- Zero distance cannot tell touching from overlapping on STL meshes, so the contact list has
  no interference band yet; C3 needs one for the fits that overlap by design.

### C2. Cut the part from the trace

**Build.**

- Simplify the trace per tool into segments (Douglas–Peucker at 0.5 µm, which keeps the
  removal exact to well below the 2 µm mesh chord), then sweep the tool assembly's
  radial projection along it with the existing `simulate::remove`. The in-process
  stock includes the clamped bar `-grip_length..0` as today.
- Spindle-synchronised moves (`G33`, `G76`) are swept at their root depth, as today, and
  marked for C6.
- Output: the simulated section after every tool, and at the end of the program.

**Gate.**

- Reference: **IntuiCAM's readback simulation compared with LinuxCNC's trajectory**
  (two independent implementations). For every bench CI case on the ModuLathe profile,
  the symmetric difference of the two final sections is at most `P · L` (blending
  tolerance times blended path length), and zero where the program has no blending.
- Reference: **closed forms**. A cylinder turned from Ø30 to Ø20 over 40 mm removes
  `π · (15² − 10²) · 40` mm³ by Pappus, within 0.01 %; a 45° chamfer and an R2 fillet
  likewise. The same section revolved and measured by Open CASCADE offline agrees in
  volume to 0.01 %.
- **Time:** 2 sessions.

**C2 result (2026-12-12).** `intuicam_nc::trace_cuts` turns a trace into toolpaths: the
samples go to the work frame (machine − G54), to the tool's reference point by its
orientation (`check::reference`, the same as the readback), and are simplified per run of
one tool and kind (motion types 1 and 4 are rapids) by Douglas–Peucker at
`TRACE_SIMPLIFY_MM` = 0.5 µm. Samples before the program's first programmed move are
skipped: the sim starts at machine zero, which with a real G54 lies inside the bar (the
start pose is a C3 matter). `simulate_trace` then runs the plan's own material removal
(`Plan::simulate_material`) on them. The readback (`check`) now returns its material too.

The gate runs on a Ø20 × 40 shaft with a 2 × 45° chamfer planned for the ModuLathe v2:
live against LinuxCNC in the LinuxCNC CI job, and on the recorded run
`tests/reference/linuxcnc/traces/c2_chamfered_shaft.*` on every push (0.1 s). Results:
25 696 samples become 251 points in 3 cuts.

| Check | Value | Bound |
|---|---|---|
| cylinder z −35…−5 vs Pappus π·10²·30 | 9 424.582 vs 9 424.778 mm³ (2·10⁻⁵) | 10⁻⁴ |
| removed bar z −35…−5 vs Pappus | within 10⁻⁴ | 10⁻⁴ |
| chamfer flank z −1.6…−0.4 vs frustum | 305.785 vs 305.815 mm³ | lateral area × (post deviation + P + s) = 0.480 mm³ |
| trace vs readback, symmetric difference | 0.0071 mm² | (P + s)·L = 0.43 mm² (L = 284 mm) |
| outer radius, trace vs readback | 0.27 µm | P + s = 2 µm |
| gouge, holder, rapid, fixture depth on the trace | ≤ 0.76 µm, fixture 0 | post deviation + P + s = 5.5 µm |

The chamfer is checked on its flank only, and against a bound from the tolerances rather
than 0.01 %: the post fits arcs through the planned corners (arc tolerance 3 µm), so the
program, and both simulations of it, differ from the drawn chamfer near its ends by
design. Render: `docs/images/issues/c2-trace-cut.png` on branch `docs/issue-images`.

Not yet covered, carried to C4/C5: the R2 fillet and the Open CASCADE volume cross-check,
and the gate on every bench case on the ModuLathe profile (needs one recorded run per
case).

### C3. Check every collision along the run

**Build.** `intuicam-nc::closed_loop::collisions(trace, kinematics, stock_history)`:

| Pair | Space | Rule |
|---|---|---|
| Insert cutting edge vs in-process stock | 2D | Cutting. Allowed in feed moves with the spindle at speed; **critical** in rapids or with the spindle stopped |
| Insert body, holder, toolpost vs in-process stock | 2D | **Critical** (holder rub, the bench's `holder-collision`) |
| Tool assembly vs chuck body and swept jaw envelope | 2D | **Critical** |
| Toolpost, cross slide, carriage vs chuck, headstock, tailstock, quill, bed covers | 3D | **Critical** at contact; **quality** finding under a 1 mm rapid margin (margin is a design choice, not from a standard) |
| Moving groups vs each other and vs static parts outside the contact list | 3D | **Critical** |
| Trace beyond soft limits, axis crossing (PR 191), spindle reversal under load | trace | **Critical** |

Continuity: between two samples a pair is safe if its distance at the first sample
exceeds the largest displacement of any point of the moving group to the second (at
1 kHz and 50 mm/s that is 0.05 mm, plus the rotation of the jaw envelope, which is
zero because it is revolved). Otherwise the interval is subdivided (conservative
advancement), so no contact between samples is missed. Every critical finding carries
the program line (`motion.program-line`), machine time and a render of the pose.

**Gate.**

- Reference: **sabotage corpus** of programs with a known collision, each constructed so
  the contact point and line are known in closed form: rapid into a jaw, holder into a
  shoulder, cross slide into the tailstock, carriage into the chuck past the Z limit
  set too generously, tool change at a pose that swings the toolpost into the part.
  100 % detected, at the right program line, contact point within 0.1 mm.
- Reference: the **clean bench corpus** on the ModuLathe profile: zero critical
  findings that the 2D plan check does not also report (differential against the
  existing `holder-collision-*` and `chuck-collision-*` checks). Every disagreement is
  an issue.
- Reference: **Open CASCADE `BRepExtrema_DistShapeShape`** offline on the B-rep parts at
  50 sampled poses: the BVH mesh distance agrees within the tessellation chord plus
  1 µm.
- **Time:** 3 sessions.

**C3 result (2026-12-12).** `intuicam_nc::closed_loop`:

- **3D** (`machine_collisions`): every slide part (carriage, cross slide, toolpost; the sim's
  Vismach STLs) against everything it moves against, by name minus the 19 designed contacts
  and two pairs that are flush upstream but 0.2 µm apart in the single-precision STLs
  (`contacts.json`, `flush`; the C1 gate now checks they stay under 1 µm): 1 556 pairs.
  The spindle group is checked as each part's **revolved envelope** (`spindle_envelope`:
  a stepped `(z, r)` section, 0.1 mm steps, from the largest vertex radius of the
  triangles in each step; the distance to the axis is convex, so it peaks at a vertex; the
  mesh of revolution is circumscribed), so a turning jaw is never missed between samples
  and no rotation enters the continuity bound. **Continuity**: conservative advancement
  (Mirtich 1996): a pair is measured again only when the relative displacement since its
  last distance reaches that distance (bounding boxes first, the BVH mesh distance only when
  close); inside an interval that could close the gap, it advances in steps of the current
  distance until contact (1 µm) or the interval's end. Between two samples LinuxCNC moves
  along a chord within `a·Δt²/8` = 0.06 µm of its path (500 mm/s², 1 ms). One finding per
  pair: the first rapid within 1 mm of a part that does not slide (quality), the first
  contact (critical), each with line, machine time interpolated inside the servo period,
  X/Z and both witness points. On the Intui lathe the operator moves the tailstock at the
  program's stops: from there on it stands where the comments tell them to put it
  (`tailstock_orders`, `Stand`; issue #543), and the way there counts as one straight move.
  The turret's disc stands with the tool's station at the work and is the solid it sweeps
  only while it changes tools (`During`).
- **2D** (`stock_collisions`): the plan's own simulation on the trace, with feeds with the
  spindle stopped swept as rapids (`trace_cuts_by`); each kind of hit (rapid or stopped
  spindle into material, holder, tool or holder in the chuck) is located at its first
  sample by bisection over trace prefixes. Rapid-only stretches of a tool are now kept
  (they remove nothing, but what they run into is a collision; the C2 gate is unchanged).
- **Trace** (`trace_findings`): first sample beyond each soft limit, spindle reversal during
  a feed. `check_run` runs all three.

**The twin's setup.** The C2 recording ran with G54 X 25, Z 126.372: the part 25 mm off the
twin's axis and far in front of its jaws, fine for removal but not a setup the 3D check can
stand for. The C3 corpus runs with the plan's chuck face on the twin's jaw face and work
`X0` on the axis (`G54 Z = −40 − chuck_face`, X 0).

**Gate.**

| Case (recorded LinuxCNC run, line marked `(EXPECT)`) | Finding | Closed form | Found |
|---|---|---|---|
| toolpost into the jaws, `G00 Z-60.` at X 15 | Toolpost60 / jaw envelope, 3D (after the tool's own 2D hit on the jaw face, same line) | Z −40 − 9 = −49.000 (middle jaw step at z −9, toolpost's chuck-side face at the tip) | −48.999 |
| cross slide into the tailstock, `G00 Z200.` at X 30 | top-plate guards / TailstockPlate, 3D | Z 344 − 163 − 40 = 141.000 | 140.999 |
| rapid, tool into a jaw, `G00 Z-70.` at X 50 (toolpost clear of the jaws) | T1 / chuck, 2D | first contact of T1's parts with the plan's chuck section, −57.9996 | −58.036 |
| rapid into the bar, `G00 X10.` at Z −10 | T1 / bar, 2D | X = bar radius − T1's lowest point − rε, 11.0004 | 10.963 |
| feed with the spindle stopped, `M05` then `G01 X10.` | T1 / bar, 2D | same | 10.950 |

All five at the right program line, within the plan's 0.1 mm: 1 µm in 3D, one servo sample
(at most 0.05 mm at the 50 mm/s rapid) in 2D. Not in the corpus: a holder into a shoulder
(the 2D holder check is the plan's, already covered by the bench), the carriage past a Z
limit set too generously (needs a second ini) and a turret swing at a tool change (the
ModuLathe has a one-position toolpost). Soft limits and spindle reversal are unit-tested on
synthetic traces (LinuxCNC refuses a move beyond its limits).

- Reference: **Open CASCADE** 8.0.1.1 `BRepExtrema_DistShapeShape` on the B-rep parts, 50
  poses of slide parts approaching the tailstock and the headstock
  (`tests/reference/closed_loop/occt_distances.*`): the mesh distance agrees within
  0.015 µm (bound: chord 2 × 10 µm + 1 µm).
- **Clean run, differential**: the C2 shaft's posted program on the twin's setup. Its
  readback has no collision, and the run check finds none in 2D or 3D. Until issue #234 the
  twin centred the 60 mm toolpost on the tool tip in `Z`, so the toolpost reached 30 mm past
  the tip towards the chuck and ran into the jaws on line 45; the tip now sits in the
  toolpost's chuck-side face (like the upstream parting blade), in IntuiCAM and the sim.
- Speed: the whole corpus replays in 3.3 s (debug profile), the 3D walk of a 25 696-sample
  run in about 1.2 s with 4 644 exact mesh distances.

Renders and a 23 s video: `c3-*.png` and `c3-collision-check.mp4` (project files, PR).

### C4. Compare the cut part with the model

**Build.**

- **Geometry.** The final simulated section against the exact section of the model
  (PR 195): per B-rep face, the signed deviation along the face normal (material left
  positive, gouge negative), its maximum, minimum and the area beyond 1 µm. Faces the
  section cannot see (non-revolved features) are listed as *not verified*.
- **Size tolerances.** Each PMI size callout, linked to its faces (PR 195), is checked
  on the simulated part with ISO 14405-1 two-point size by default (local size along
  the face), through the existing `dimension.rs` zones and ISO 14253-1:2017 decisions.
  The simulation's uncertainty (trace sampling, Douglas–Peucker tolerance, mesh chord)
  is the measurement uncertainty that widens the indeterminate band.
- **Geometric tolerances** (ISO 1101: runout, cylindricity, perpendicularity,
  coaxiality, profile). With nominal kinematics a turned feature is ideal in form, so
  form tolerances are reported as *met by construction, not verified*. Position-type
  tolerances that the program can still violate (axial distances between faces,
  coaxiality between setups after a `G54` → `G55` transfer, profile of a surface) are
  evaluated on the section.
- Report as JSON, an SVG/PNG deviation map on the section, and a 3D render of the
  revolved part coloured by deviation. QIF (ISO 23952) results export follows in
  roadmap phase 5.

**Gate.**

- Reference: **deliberate errors with closed-form outcomes.** The collar shaft with its
  `h7` journal: shift the X offset by `+0.010, +0.020, +0.050 mm` in the posted program;
  the simulated diameter grows by exactly twice that, and the decision moves from
  conformance to indeterminate to non-conformance at the ISO 286-2 limits.
- Reference: **ISO 286-2 tables** (already in tests) for the zones; **ISO 14253-1:2017**
  decision rules.
- Reference: **NIST MBE PMI test models** (AP242) for callout reading and linking. nist.gov
  is not reachable from the cloud; fetch them once on Niklas's computer and keep only
  the measured values and their source in `tests/reference/step/SOURCE.md` (not the
  files, unless their licence allows).
- Reference: the **ISO 13041-6 turning test piece** as a corpus part (dimensions and
  tolerances **unverified** until checked against a licensed copy).
- **Time:** 3 sessions.

**C4 result (2026-12-12).** `intuicam_cam::deviation::face_deviations` measures the final
section cut from the trace against the exact section (PR 195) at stations every 0.02 mm
along each face's meridian, along the nominal normal (lines: perpendicular, arcs: the
radius through the station), material left positive, gouge negative. Per face it gives
the range over every station and over its core (farther than 0.8 mm from the face's ends,
the largest common nose radius: at the ends the planner's ISO 13715 edge breaks and the
nose radius stand off by design), the area beyond 1 µm and the stations with nothing within
1 mm (not machined, or a part still on the bar). Faces that are not of revolution are listed
as not verified. Sizes go through the existing `verify_dimensions` (ISO 14405-1 two-point
size: the scan-line diameter at each gauge station) with the PMI's ISO 286 classes on their
linked faces and ISO 14253-1:2017 decisions; the uncertainty is the simulation's: the trace
is LinuxCNC's own servo-rate position, so the cut surface stands off the executed path only
by the Douglas–Peucker `s` on each side, `U = 2s = 1 µm` on a diameter.
`polygon_section` gives parts known only as a polyline (bench parts) the same check.

Gates (`crates/intuicam-project/tests/closed_loop_part.rs`, live on main and pull requests,
recorded runs `tests/reference/closed_loop/c4_*` on every push):

| Check | Result | Reference, bound |
|---|---|---|
| Collar shaft (`collar_shaft_fits_occt.step`, Ø20 h6 from its PMI), G54 X +0 | Ø19.9904…19.9963 from the valleys to the crests of the feed marks (#448), **conforms**; path −4.4 µm = the mid-zone aim less half the marks | ISO 286-2 h6 over 18–30 mm: 0 / −13 µm |
| G54 X +2 µm (radius) | Ø19.9944…20.0003, **indeterminate** | Ø grows by 2δ within U; ISO 14253-1 §5 |
| G54 X +10 µm | Ø20.0104…20.0163, **does not conform** | same |
| G54 X −5 µm | Ø19.9804…19.9863, **does not conform** | same |
| Ø12 H7 bore of the collar shaft | not machined (no drill in the default set, the plan's own incomplete finding); its face has no surface within 1 mm, the size does not conform | plan finding |
| Fillet head (`fillet_head_occt.step`), every face's core incl. the R2 fillet | −0.87 … +0.06 µm | post deviation + P + s = 5 µm |
| R2 fillet solid z −2…0 | 576.643 vs 576.793 mm³ | π(136 + 16π − 8/3), lateral area × 5 µm = 0.92 mm³ |
| Volume of each cut part vs Open CASCADE revolve | 0.95·10⁻⁵ (collar), 5.8·10⁻⁷ (fillet) | 10⁻⁴ (plan) |

The deliberate errors were chosen for h6 at Ø20 (13 µm zone) and `U` = 1 µm, so that the
three decision zones are each hit with margin; the plan's +10/+20/+50 µm would all land in
non-conformance at this size. Open CASCADE builds a section edge within a fraction of a µm
of parallel to the axis as an exact cylinder at one radius, which is why its volume of the
collar shaft (journals tapered by 0.35 µm in the cut) differs by 10⁻⁵ from the polygon's
exact Pappus volume, which it confirms on the planar section to 10⁻¹⁵.

Bench cases (`crates/intuicam-bench/tests/closed_loop_bench.rs`, live only: a recorded run
per case would add 0.5 MB each): the `paulimot-ci` parts planned for the ModuLathe v2,
posted, run in LinuxCNC and cut from the trace, against IntuiCAM's readback of the same
program (two independent implementations). Per case the sections differ by at most
`(P + s)·L` (C2), every station away from face ends and the parting web deviates the same
within `P + s`, and every size gets the same ISO 14253-1 decision. Seeds 0–11 (default; 11 min): 11 runs, seed 0 skipped because its
program is not released (the bench's known holder collision of T7); sections differ by
0.008–0.026 mm² against bounds of 0.23–2.4 mm², stations by at most 1.08 µm (bound 1.5 µm),
all 70 sizes with the same decision.

Not yet covered: ISO 1101 geometric tolerances (the PMI reader takes only size classes so
far; form is met by construction with nominal kinematics), NIST MBE PMI models (nist.gov is
not reachable from the cloud), the ISO 13041-6 test piece (needs a licensed copy), and the
second setup (`G55`) of a flipped part.

Renders and a 15 s video: `c4-*.png` and `c4-part-vs-model.mp4` (project files, PR).

### C5. One verdict, in CLI, bench, CI and app

**Build.**

- `intuicam verify part.step --machine modulathe-v2 [--lathe-sim DIR] [--linuxcnc DIR]`
  runs the whole loop and writes one report: verdict (**proven**, **proven with
  findings**, **refused**, **not verified**), every stage with its result and time,
  renders of every critical pose.
- The verdict feeds the release gate (roadmap step 1): a critical finding from the loop
  blocks posting like any other.
- Bench: a `closed-loop-*` check per corpus case on the ModuLathe profile.
- CI tiers (fits the existing fast/full split):
  - every push: the C2/C3/C4 logic on **recorded traces** checked in under
    `tests/reference/closed_loop/` (small CSV fixtures, text only), no LinuxCNC needed;
  - main, pull requests and manual runs: the full loop against live headless LinuxCNC
    on the bench CI profiles;
  - the loop on the whole corpus before a release.
- App: a "Verify on machine" action that runs off the UI thread (backlog 8), shows the
  run in the 3D machine view with a time slider and jumps to each finding.

**Gate.**

- The three sample parts (collar shaft, threaded sleeve without thread faces, fillet
  part) and the bench CI profiles reach **proven** or a finding that the 2D plan check
  also reports; every disagreement has an issue.
- The sabotage corpus from C3 and the deliberate errors from C4 are **refused** through
  the CLI, not only in unit tests.
- **Time:** 2 sessions.

**C5 result (2026-12-12).** `intuicam_project::verify` runs five stages on a job, the
program as run and its trace, and gives one verdict (strongest first: **refused**, **not
verified**, **proven with findings**, **proven**):

| Stage | Checks | From |
|---|---|---|
| plan | the plan's findings | planner |
| program read back | the program as run, read back and simulated | readback |
| run on the machine | trace present, every motion line reached, no missed servo period, no LinuxCNC error | C0 |
| machine and collisions | 3D slides vs machine, tool/holder vs bar and chuck (2D), soft limits, spindle | C3 |
| part against model | faces vs the exact section, sizes per ISO 14405-1 / ISO 14253-1:2017 | C2, C4 |

Every finding carries the program line (`motion.program-line`), its block, the machine time
and `X`/`Z`. A size or face finding is located at the last feed sample that passes its spot.
A size the plan's own simulation also fails (the undrilled Ø12 H7 bore, a part left on the
bar) is the plan's finding: incomplete, not refused. A face beyond its general tolerance
(ISO 2768-1 or the job's tighter one), away from its corners and the parting web, is
critical. No I/O and no clocks in the core: the front end passes a clock for stage times.

`intuicam verify part.step` takes every `plan` option, then replays `--trace run.csv[.gz]`
(with `--program` for a run of another program on the same plan) or runs LinuxCNC live
(`--linuxcnc DIR --lathe-sim DIR`, one instance at a time through a lock file). It writes
`report.json`, `report.md` and one render per located finding: the half-section with the
model, the material the run leaves, the last 4 s of tool path, the tool and the spot,
plus a deviation inset for part findings; for a machine contact also a 3D pose of the twin
(software z-buffer in the CLI, the two parts in colour and seen through what hides them,
the spindle turned so the part hit stands at the contact). After the first machine contact
only the contacts of the same 2 ms are drawn; later ones are listed. Exit status 0 for
proven (with findings), 3 not verified, 4 refused.

Gates (`crates/intuicam-cli/tests/verify.rs`; recorded runs on every push with the pinned
sim meshes, live on main and pull requests):

| Run | Verdict | Reference |
|---|---|---|
| 5 C3 sabotage programs (recorded) | **refused**, the first critical run finding on the `(EXPECT)` line, its block quoted | C3 closed forms |
| C3 clean shaft program (recorded) | proven with findings (the plan's tool-reload note) | readback, C3 #234 |
| Collar shaft G54 X +0 / +2 µm (recorded) | proven with findings (plan's bore and partial parting; +2: both h6 in the uncertainty zone) | ISO 286-2, ISO 14253-1 |
| Collar shaft G54 X +10 / −5 µm (recorded) | **refused**: both Ø20 h6 journals out of tolerance, located on their finishing cuts at X 10.0 | same |
| Fillet head (recorded and live) | proven with findings (partial parting web) | C4 fillet gate |
| Rapid into the bar (live) | **refused** on its `(EXPECT)` line | C3 |

Without the sim meshes the 3D stage cannot run and a clean run is **not verified**
(tested). Run times: about 2.5 s for the collar shaft's 40 s run (1,556 part pairs).

Found on the way: issue #286. The run check refused the fillet head's parting retract
as a rapid into material (1 µm). The trace's planner labels (`motion.program-line`,
`motion-type`, `current-vel`) lead `joint.N.pos-fb` by 3 servo periods (cubic joint
interpolation plus feedback), so the end of the plunge was labelled as the retract.
`MachineTrace::label_lead` finds the shift by least squares of planner speed against
position speed (3 on every recorded run), and `check_run` aligns the labels first.

Open in C5: the bench `closed-loop-*` check per corpus case, the app's "Verify on machine"
action (backlog 8), and the verdict in the release gate of `plan`.


### C6. Threads in the loop (with backlog 5)

Depends on the B-rep thread plan: P3 (pass-by-pass helical simulation) and P4
(in-process B-rep with thread ends).

- The trace gives the spindle angle with every `G33`/`G76` sample, so each pass is
  simulated in the helical section `(r, ζ = z − P·θ/2π)` from what LinuxCNC actually
  did, including its spindle-sync start and the run-out.
- Thread faces move from *not verified* to checked: `d2` against ISO 965 limits (the
  owner's licensed values, not committed), flank and root against ISO 68-1.
- **Gate:** LinuxCNC's recorded `G76` expansions (already in `tests/reference/linuxcnc/`)
  and the helical Pappus volume from the thread plan. **Time:** 2 sessions after P4.

### C7. The real machine (later, roadmap phase 5)

Run a proven program on the real ModuLathe, measure the part, and compare the
measurement with the C4 prediction. Only then can deflection and machine-error models
(roadmap phase 4) be accepted. Out of scope for this plan beyond keeping the report
format ready for measured values (QIF).

## 4. Timeline

| Phase | Sessions | Depends on | Repos |
|---|---|---|---|
| C0 Record the run | 2 | — | sim |
| C1 Drive the twin | 3 | C0, PR 222, sim PR 9 | IntuiCAM, sim |
| C2 Cut from the trace | 2 | C0 | IntuiCAM |
| C3 Collisions along the run | 3 | C1, C2 | IntuiCAM |
| C4 Part vs model | 3 | C2, PR 195 | IntuiCAM |
| C5 Verdict, CLI, bench, CI, app | 2 | C3, C4 | IntuiCAM, sim |
| C6 Threads | 2 | C5, thread plan P3/P4 (blocked by #220) | IntuiCAM |
| **Total to C5** | **15** | | |

C2 can run beside C1, and C4 beside C3, so two threads can bring C5 in about ten
sessions of elapsed time.

## 5. Overlap with the roadmap

- **Backlog 5 (threads as B-rep).** C6 is the meeting point: the loop provides the
  spindle-angle trace, the thread plan provides the helical simulation. Until P3 lands,
  thread faces are *not verified* in every report.
- **Backlog 8 (performance).** The loop is the largest new workload and should be one
  of the first cases of its benchmark corpus. Numbers below are targets to measure,
  not promises:
  - assembly meshes from cache in under 10 s (today about 4 min to build);
  - trace analysis (C2 + C3 + C4) of a 3-minute program (180 000 samples) under 30 s
    native release, helped by the Douglas–Peucker simplification and conservative
    advancement skipping most samples;
  - wall time of the live run about the program's machine time divided by the feed
    override; this is why every push uses recorded traces.
  The loop's stage timings go into backlog 8's `--timings` spans from the start.
- **Backlog 6 (bench).** C3's sabotage corpus and C5's `closed-loop-*` checks extend the
  bench; known failures stay visible in every report.
- **Backlog 4 (machines).** C1 needs the open chuck issues settled; the declared contact
  list will also expose assembly mistakes in the machine model.
- **Issue #200** (cycle time ignores spindle acceleration) gets a direct reference: the
  trace's `spindle.0.speed-out` against IntuiCAM's timing model.

## 6. Risks

- **Real-time sim in CI.** `uspace` on shared runners can miss deadlines; a missed
  servo period shows as a gap in the trace. The C0 gate counts rows, and a run with
  gaps is repeated once, then reported as *not verified*, never passed.
- **Mesh size.** 77 parts at a fine chord is millions of triangles. Group-level BVHs,
  convex hulls for far-field rejection, and the fine mesh only near contact.
- **Pose zero.** The mapping from LinuxCNC machine coordinates to the assembly frame
  was chosen by hand in sim PR 9 (tool tip at machine zero on the stock face). C1's
  Vismach gate pins it; a mismatch is an issue, not a tuned offset.
- **False confidence.** A perfect-machine simulation proves the program, not the
  machine. The report states this on every verdict.

## 7. Standards to add to `docs/standards.md`

ISO 14405-1 (size specification), ISO 1101 (geometric tolerancing), ISO 13041-6
(turning centre test piece), ISO 230-1 (machine geometry, for C7), ISO 10303-242 (PMI
in STEP), ISO 23952 (QIF), ISO 12100 (risk assessment before use). Values from any of
them are marked **unverified** until checked against a copy.

## 8. Decisions for Niklas

Taken on the recommendations below when C0 started (2026-12-11), unless Niklas changes them.

1. **CI tier.** Recommended: recorded traces on every push, live LinuxCNC on main and
   pull requests (as the existing LinuxCNC job). Alternative: live on every push, which
   adds the program's machine time to every CI run.
2. **Model source in tests.** Decided 2026-12-24: the sim repo's STEP parts through the pinned
   fetch CI already does, so IntuiCAM stays free of models. Distances are taken between
   triangles made from them, at most 0.05 mm off (until then: STL files). The B-rep distance oracle
   (Open CASCADE) needs the part files and stays an offline check.
3. **Where the collision check lives.** Recommended: in IntuiCAM (Rust, reusable in the
   app and in wasm), with LinuxCNC only supplying the trajectory. A LinuxCNC-side check
   (Vismach collision) would be GPL-adjacent and not usable in the browser.
