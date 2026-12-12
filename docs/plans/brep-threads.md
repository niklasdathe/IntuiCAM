# Plan: real thread geometry as B-rep, simulated pass by pass

Status: plan, 2026-12-11. Nothing here is implemented yet. Tracks Niklas's ask: model and
simulate actual helical thread geometry as B-rep solids, not only the `(z, r)` profile
with thread annotations, and dial in fits with toolpath offsets.

## 1. Where IntuiCAM stands today

- **Threads are profile features.** `intuicam-tooling::thread` has the ISO 68-1 basic
  profile (closed form from the fundamental triangle), DIN 13-1 root `h3 = 17/24·H`,
  ISO 261 pitches and ISO 965-1 g/G deviations (both **unverified**, from FreeCAD's
  tables). Tolerance grades (`Td2`, `TD2`) are not implemented.
- **Planning.** `intuicam-cam::thread::place` finds the crest cylinder (outside at `d`,
  inside at `D1` or drawn at `D`), the DIN 76-1 undercut behind it, and `end_z` ends the
  full-depth pass in the undercut. `ThreadCycle` reproduces LinuxCNC's `G76` move for move
  (`J·n^(1/R)`, `Q`, `H` spring passes), checked against three recorded LinuxCNC expansions.
- **Simulation is 2D.** `intuicam-cam::simulate` sweeps convex tool outlines in the lathe
  half-plane with `geo` booleans. A threading pass is a straight sweep at the pass depth,
  so the simulated part shows a plain cylinder cut to the root, not a helix.
- **Readback.** `intuicam-nc::read` reads `G33`, `G32` and `G76` back; the bench's
  `thread` check (`intuicam-bench::threads`) compares the posted lead with the pitch.
- **B-rep.** PR 195 keeps the STEP B-rep and PMI (`AnalyticFace`, `exact_profile`,
  `tolerance_callouts`). Freeform faces (where a modelled thread's flanks land) are only
  named (`AnalyticFace::Freeform`), not used.

## 2. What the pinned solidcore (`a03e091`) already has

Read at the pinned commit; paths are in `tangency-labs/solidcore`.

| Need | solidcore | Where |
|---|---|---|
| Helical sweep of a groove section | `screw_sweep`, `screw_sweep_with` (walls lifted within a tolerance of the true screw surface, each wall keeping its exact screw definition), `screw_sweep_radial` with a radial law `(turn, offset)` | `solidcore-ops/src/sweep.rs`, `solidcore-sweep/src/sweep/screw.rs` |
| Cut it into a rod or bore | `boolean(rod, tool, Subtract)`; its own test cuts an M12 groove and checks validity | `solidcore-ops/src/boolean.rs`, `stitch.rs` test `a_thread_s_root_merged…` |
| Swept volume of a solid under a screw motion | `swept_volume(body, Motion::Screw{..})`, `swept_volume_along(path)`; exact for planes, cylinders, cones, spheres, tori; refuses B-spline faces | `solidcore-ops/src/swept_volume.rs` |
| Thread catalogue with ISO 965 limits | 2,176 threads; ISO 965-1/-2/-3 limits per class from the standards' free sample pages and their rule, each cell with its provenance; `modelled_groove` (groove at the middle of a class), `groove_section`, `fits` | `solidcore-kernel/src/threads/{metric,catalogue}.rs`, `solidcore-ops/src/threads.rs` |
| STEP faces that wind round an axis several turns (thread flanks) | read into "wound" faces with pcurves that count turns | `solidcore-step/src/assembly/wound.rs`, `topology/swept.rs` |
| Volume, check, tessellation | `Body::volume`, `check(CheckLevel::All)`, `solidcore_tess::plan` | |

So the kernel work is small. The plan is mostly integration, simulation, measurement and
verification.

### Spike (2026-12-11, native release build, one core)

M20×1.5 groove (ISO 68-1 basic, flat root `P/4`) cut into a Ø20 × 20 rod:

| Step | Time |
|---|---|
| `screw_sweep` (16.3 turns, tolerance `P/10⁴`) | 0.92 s |
| `boolean` Subtract | 0.97 s |
| `check(All)` (valid) | 0.60 s |
| `volume` | 0.53 s |
| `solidcore_tess::plan`, chord 0.01 mm (100 faces) | 0.04 s |
| 8 passes, each its own screw sweep subtracted from the last result | 56 s (≈ 7.5 s per pass after the first) |

- The screw sweep alone equals the helical Pappus volume `turns · 2π · ∫ r dA` to 6e-16.
- **Kernel finding, withdrawn (2026-12-12).** The cut body came out 3.25 mm³ short of the
  closed-form removed volume at every rod length, the rod's `z = 0` end face keeping
  material over about 150°. Render: `docs/images/thread-brep/spike_end_faces.png`. Filed
  as issue #220. The kernel was right: `screw_sweep`'s `origin` is only a point on the
  axis, and the sweep starts where the profile lies. The spike drew the groove at `z ≈ 0`
  with the origin two pitches lower, so the tool began at the end face and missed the half
  turn entering below it. With the profile at the sweep's start the removed volume equals
  the closed form (`crates/intuicam-io/tests/thread_groove.rs`, at whole and non-whole
  pitch lengths), at solidcore `41c171a`. Rule for the wrapper: draw the section where
  the sweep starts, past the stock's end by more than the groove's width.

Conclusions: one B-rep boolean per thread is affordable (about 2 s native); one per pass
is not (a minute for an M20). Pass-by-pass removal must not be done with B-rep booleans.

## 3. The key idea: simulate in the helical section, build the B-rep once

A single-start thread is cut by passes that all move with the same screw motion
(lead `P`, synchronised to the spindle index, which `G33`/`G76` guarantee). In the
helical frame `(r, ζ)` with `ζ = z − P·θ/2π`, every such pass is a plain 2D sweep of the
insert's section in the axial plane along the pass's `(r, ζ)` path: radial infeed moves
in `r`, the compound angle `Q` shifts `ζ`. So:

1. **Per pass, in 2D, exactly:** the groove section after pass `n` is the union of the
   insert sections at every pass position, computed with the existing `simulate::sweep`
   / `geo` machinery in the helical section. Microseconds to milliseconds per pass.
2. **Once, in B-rep:** threaded solid = turned solid − `screw_sweep(groove section)`.
   One boolean per thread and setup.
3. **Only the ends are 3D:** run-in (spindle sync and acceleration) and run-out (the tool
   retracting while the spindle turns, LinuxCNC `G76 L/E` taper, or the abrupt retract
   into an undercut) are not invariant under the screw motion. They are modelled
   locally: a `screw_sweep_radial` law for a taper, or `swept_volume_along` for the last
   fraction of a turn, cut into the solid near the undercut only.

Validity: exact when the cutting edge lies in the axial plane (insert at centre height,
zero rake on the rake face), which is how threading inserts are made and set. The helix
angle `atan(P/πd2)` changes flank clearance, not the cut profile; it is checked as a
collision (insert flank against the thread flank), not as removal. Multi-start threads
are `n` sections at `P/n` phase shifts, lead `n·P`.

## 4. Phases

Sizes: **S** up to a day, **M** two to four days, **L** a week or more. Every acceptance
test names its outside reference (CLAUDE.md rule 1).

### P0. Kernel gate and wrapper (S)

- `intuicam-io::thread_brep` (host-independent; solidcore already builds for wasm): build
  a groove section, sweep, subtract, with guards: valid solid, volume against the
  closed form, end faces congruent.
- #220 was a mistake in the spike, not a kernel bug (see the spike above), so P0 is
  unblocked. The guards stay: they catch a section placed after the sweep's start.
- **Acceptance:** helical Pappus volume `V = (L/P)·2π·∫ r dA` of a rod with a through
  groove to 1e-6 relative at lengths that are and are not whole pitches; faces `kP`
  apart congruent; the same solid built by Open CASCADE offline
  (`BRepOffsetAPI_MakePipeShell` with a helix auxiliary spine, cadquery-ocp), volumes
  within 1e-6.
- **Risk:** none known from the kernel. Note that cutting a longer rod and facing it back
  with a planar boolean does not cure a misplaced section: it keeps the same shortfall.

### P1. Nominal threaded solids (M)

- External: ISO 68-1 basic profile with the DIN 13-1 root radius `R = H/6` (an arc in
  the section, `Curve::Arc`), crest at `d + es`. Internal: crest at `D1 + EI`, root at
  `D`. Left hand by the sweep's sense.
- Placement from `thread::place`: thread length, run-out through the front chamfer (the
  chamfer's cone trims the groove exactly), into the DIN 76-1 undercut at the back.
- Optional section form from solidcore's `modelled_groove` (middle of a class).
- **Acceptance:** volume against the helical Pappus closed form; flank angle 60° and
  pitch `P` measured on the body's axial section (ISO 68-1); `d2` measured on the solid
  with the three-wire construction (§P5) equals ISO 68-1 `d2 = d − 0.649519·P`; a STEP
  export read back by Open CASCADE with the same volume.
- **Risk:** booleans of screw walls with cones (chamfer) and the undercut's tori. Test
  each pair early.

### P2. Threads from STEP: modelled and cosmetic (M–L)

- **Modelled threads.** A modelled thread arrives as wound B-spline or swept flanks.
  Recognise it: sample each freeform face, fit a screw motion (axis, lead, hand) by least
  squares, check that the flanks are ruled lines at ±30° in the axial section, group
  the faces into one thread feature `{d, P, hand, length, internal}` and map it to an
  ISO 261 designation. Then collapse it to its crest cylinder in the turning profile,
  because a sawtooth section would mislead the planner, and keep the faces linked to the
  thread feature for PMI.
- **Cosmetic threads.** A cylinder at the major (shaft) or minor (hole) diameter plus a
  thread callout. Read the callout from semantic PMI where present, and from the
  presentation text (`M20x1.5-6g`) where not. How AP242 carries a cosmetic thread is to
  be confirmed against the CAx-IF Recommended Practices for PMI and for Supplemental
  Geometry (mbx-if.org), not guessed. Drawing conventions per ISO 6410-1.
- **Acceptance:** test files we build ourselves (FreeCAD PartDesign modelled threads and
  Open CASCADE sweeps, written to `tests/reference/step/` with a `SOURCE.md`); the
  recognised axis, pitch and diameters equal the construction values to 1e-6; our own
  P1 export read back gives the same thread. NIST MBE models once reachable.
- **Risk:** CAD systems write threads very differently; some approximate flanks with
  coarse splines. Report the fit's residual and refuse above a bound.

### P3. Pass-by-pass simulation in the helical section (M)

- From `ThreadCycle` and from read-back `G76`/`G33` programs: each pass's `(r, ζ)` path,
  swept with the insert's axial-plane section (60° full profile with its nose radius, or
  a partial-profile insert's own outline).
- Outputs per pass: chip section area, the groove section after the pass, gouge against
  the protected profile, material left against the ISO profile.
- **Acceptance:** after the full-depth pass the section equals the insert profile at
  depth `K` (closed form); with `R = 2` the chip area per pass is constant
  (`Δap ∝ √n`, Sandvik's decreasing infeed; LinuxCNC G76 reference); LinuxCNC's own
  `G76` expansion (the three recorded references) gives the same section as our passes;
  for `Q = 29.5°` the trailing flank sees only the 0.5° sliver after the first pass.
- **Risk:** low. Reuses tested 2D code.

### P4. B-rep of the in-process part, with thread ends (M)

- In-process solid = turned solid − `screw_sweep(section)` per setup, cached by a hash of
  section and placement.
- Ends: the run-out as the tool retracts (abrupt retract into the undercut, or `G76 L/E`
  taper via `screw_sweep_radial`), and the run-in. The insert's swept body against the
  shoulder behind the undercut as a 3D collision check.
- **Acceptance:** a taper run-out's removed volume against the closed-form integral of
  the radial law; the last full-depth point lies where `end_z` puts it; the insert body
  stays clear of the shoulder (distance to an Open CASCADE `BRepExtrema` result on the
  same solids, offline).

### P5. Fit targets, offsets and measurement (M), Niklas's follow-up

- **Target.** Per thread: basic, middle of an ISO 965 class (solidcore's limits and
  `modelled_groove`), a chosen point within the band (fraction 0 to 1 of `Td2`/`TD2`), or
  a custom `d2`.
- **Offset.** A radial offset `Δr` of a 60° profile changes `d2` by `2·Δr` (both flanks
  move). Posted as a change of `K` (diameter words in `G7`) plus one or two extra spring
  passes, so the `G76` words stay standard; with `Q > 0` the change goes on the flank
  being cut (`Δd2 = Δz·√3` per axial shift on one flank). A tool wear offset is offered
  as the alternative for the operator.
- **Overrides.** `PlanOverrides` matches by operation kind (first match wins). Threads
  need a per-feature key (the thread's placement or PMI face) so two threads on a part
  get their own target and offset. The edit re-plans, re-simulates, re-posts and reads
  back, as every override does today.
- **Measure and correct.** Enter a three-wire reading `M` or a gauge result. For a 60°
  thread `M = d2 − 0.866025·P + 3·w` with the best wire `w = 0.57735·P`
  (`P/(2·cos 30°)`, closed form; the lead-angle correction is small and listed). The app
  computes the `d2` error and the offset for the next cut, and keeps a per-thread
  history in the project. A GO/NO-GO gauge (ISO 1502) gives only pass/fail, so the
  suggestion halves the remaining band.
- **Simulation shows the fit.** The simulated solid's `d2` is measured with the
  three-wire construction on the B-rep (wire cylinders touching the helicoidal flanks),
  shown against the class band, and the mating thread (nominal, or the middle of `6H`
  for a `6g` shaft) is placed to show flank clearance and axial play.
- **Acceptance:** the three-wire formula against its closed-form derivation and a
  published worked example (handbook, edition and page cited); `Δr → Δd2 = 2Δr` on the
  B-rep to 1e-6; the posted `K` change read back from LinuxCNC's expansion.

### P6. ISO 965 verification with Niklas's licensed values (S–M)

- Niklas checks the values. Only transcribed numbers go into tests, with the clause
  cited, never the text or tables (CLAUDE.md working agreements).
- Cross-check solidcore's ISO 965 limits (free sample pages plus rule, each with its
  provenance) against the licensed tables. Differences become findings, upstream or
  ours. Then implement `Td2`/`TD2`/`Td`/`TD1` in `intuicam-tooling::thread` or use
  solidcore's directly.
- **Acceptance:** every simulated thread of the bench corpus lies inside its class;
  the `fit` check reports which limit is broken and by how much.

### P7. Rendering (M)

- App 3D view: the real thread mesh from `solidcore_tess` (40 ms for an M20 × 20 at
  0.01 mm chord in the spike), with a level-of-detail fallback to the cylinder for long
  fine threads. Deviation colours against the ISO profile.
- 2D lathe view: the true axial section at the view's angle (the sawtooth) instead of the
  annotation, and the per-pass animation in the helical section.
- Rendered images for every change, as for other features. The wasm build runs the
  boolean off the UI thread.

### P8. Bench (S–M)

- New checks on the existing corpus threads (ISO 261 with DIN 76-1 undercuts):
  `thread-brep-valid` (valid solid, volume against the closed form), `thread-d2`
  (measured `d2` inside the class), `thread-end` (the thread ends in the undercut, no
  gouge into the shoulder), `thread-mate` (fits its mating class).
- Renders per case; known failures listed in CI as today. The CI subset gets a time
  budget (one boolean per thread, about 2 s native).

## 5. Performance budget

| Work | Cost |
|---|---|
| Per pass, helical section (2D `geo`) | ≤ 1 ms |
| One screw sweep + boolean, M20×1.5 × 20 | about 2 s native, release |
| Per-pass B-rep booleans (not used) | about 7.5 s each |
| Tessellation for display | tens of ms |

Bounds: solidcore caps a sweep at 1,500 turns (`MAX_TURNS`); an M100 × 1.5 thread
200 mm long is 133 turns. wasm is expected to be a few times slower than native: to
measure in P0.

## 6. Order and dependencies

P0 → P1 → P3 → P4 → P5 → P8; P2 can run beside P3; P6 needs Niklas's values and can start
any time after P1; P7 after P4.

## 7. References used

ISO 68-1 (basic profile), DIN 13-1 (root `h3`, root radius `H/6`), ISO 261, ISO 724,
ISO 965-1/-2/-3 (tolerances; licensed values from Niklas), DIN 76-1 (undercuts),
ISO 6410-1 (thread drawing), ISO 1502 (gauges), ISO 10303-242 with the CAx-IF Recommended
Practices, LinuxCNC `G76` (output only, GPL), Open CASCADE (offline reference only),
helical Pappus volume and the three-wire formula (closed form).
