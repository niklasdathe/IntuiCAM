# Plan: machining playback on the machine, in 2D and 3D

Status: plan, 2026-12-14. Nothing here is implemented yet. Tracks Niklas's ask: run the
whole machining of a part on the machine in the app, in 2D and in 3D with a switch
between them, with on-screen and keyboard controls to play, pause, speed up and slow
down; 100 % (real time) is the default speed. Roadmap backlog 13.

## Today

- The Toolpaths tab (`intuicam-app::app::plan_tab`) shows one selected operation at a
  time in the 2D lathe view (`intuicam-view::lathe`). A "tool position" slider
  (`scrub`, 0..1 of that operation's path length) places the insert and holder on the
  path (`point_along`). There is no clock, no run across operations, no keyboard
  control, and the 3D view (`intuicam-view::view3d`) shows only the part and stock rings.
- Timing exists: `intuicam-nc::timing::estimate_cycle_time` gives every motion block a
  duration from trapezoidal / triangular axis profiles, the centripetal limit, the exact
  `G96` integral, spindle ramps (`spindle.N.at-speed` waits, #200) and tool changes,
  verified against live LinuxCNC (`docs/references.md`).
- The closed loop (backlog 9) has everything a 3D machine view needs: the ModuLathe v2
  full B-rep assembly and its moving groups (`intuicam-io::machine_model::full`,
  `group_motion`), poses from a LinuxCNC trace (`intuicam-nc::trace::MachineTrace::pose`,
  equal to Vismach within 2 µm, C1), material removed along a trace (`simulate_trace`,
  C2), collisions along a run (`closed_loop`, C3) and the `intuicam verify` verdict with a
  finding per program line (C5). The C2–C5 replay videos in the project files were made
  offline (three.js / pyvista), not in the app.

## What playback is

One clock, one timeline, two views.

- **Timeline.** The posted, read-back program of the job (both setups), turned into time:
  for every block its start time, duration and velocity profile, so the tool pose
  (`z`, `x`, spindle angle, tool number) is known at any time `t`. Tool changes, dwells
  (`G4`), spindle ramps and `M00`/`M01` stops are time on the timeline too. Built in the
  host-independent core (no clock, no threads; wasm unchanged); the app only supplies
  wall time.
- **Clock.** Play, pause, speed `×0.1 … ×1 … ×100` (1 = 100 % real time, the default),
  restart, step one block or one operation forward or back, jump to any time by dragging
  the time bar. Pausing on a finding is optional.
- **2D view.** The current lathe view, but showing the whole job: the material shrinks
  as the tool cuts, across all operations, with the active tool and holder at their pose,
  the current G-code line, operation, tool, feed, spindle speed, elapsed and remaining
  time.
- **3D view.** The ModuLathe v2 (the default machine) with the chuck, the in-process
  stock (revolved section), carriage and cross slide moving to the same pose, the tool in
  the toolpost, and the spindle turning (shown slowed down above a set rpm so the eye
  sees it turn). Camera as in `view3d` (orbit, zoom, presets). A **2D / 3D switch** keeps
  the clock and the time.
- **Source.** Planned (from the timeline, default) or a recorded LinuxCNC run (`.csv`
  trace from `intuicam verify --trace` or the sim repo), so a user can watch what the
  controller really did. Same controls, same views.

### Controls

On screen: a transport bar under the view (restart, step back, play/pause, step forward,
speed down, speed readout, speed up, 2D/3D switch) and a time bar with operation
boundaries and finding markers. Symbols per ISO/IEC 18035:2003 (icon symbols for
controlling multimedia software), **unverified** until the text is checked.

Keyboard (proposed; the app has no shortcuts yet, so none collide):

| Key | Action |
|---|---|
| `Space` | play / pause |
| `+` / `-` (also `]` / `[`) | speed up / slow down one step (×0.1, 0.25, 0.5, 1, 2, 5, 10, 25, 100) |
| `1` | back to 100 % |
| `→` / `←` | step one block forward / back (paused) |
| `Shift` + `→` / `←` | next / previous operation |
| `Home` / `End` | start / end of the job |
| `V` | switch 2D / 3D |

Every control reachable from the keyboard and every shortcut shown in its tooltip
(WCAG 2.2 SC 2.1.1 Keyboard, SC 2.2.2 Pause, Stop, Hide; ISO 9241-110:2020 dialogue
principles: controllability, conformity with user expectations). Shortcuts act only while
the view has focus, so they never fire inside a text field.

## Reuse

| Need | Reused from |
|---|---|
| Block times and velocity profiles | `intuicam-nc::timing` (`SegmentTiming`, trapezoidal closed forms) |
| Blocks, motions, line numbers | `intuicam-nc::read` (the readback every job already runs) |
| Material removed up to `t` | the readback simulation and `MaterialCache` (`lathe.rs`); `simulate_trace` for recorded runs |
| Machine meshes and moving groups | `machine_model::full`, `group_motion`; the sim repo's STEP parts, which its Vismach scenes draw too |
| Poses from a recorded run | `MachineTrace::pose`, `label_lead` (#286) |
| Findings on the time bar | release gate, readback, C3 collisions, C5 `verify` report (each carries a program line) |
| Holder and insert outlines | the same outlines the 2D view draws today |

## Verification (rule 1)

- **Analytic.** Position along a trapezoidal / triangular block at time `t` is the closed
  form of uniformly accelerated motion; the timeline's total equals
  `estimate_cycle_time` exactly (same model), and the pose at every block end equals the
  block's programmed end point.
- **LinuxCNC (known working implementation, output only).** On the recorded C0/C2/C3
  traces (`tests/reference/linuxcnc/traces/`, `tests/reference/closed_loop/`): the time
  each program line starts on the timeline against the trace's `motion.program-line`
  (after `label_lead`), within a stated tolerance per line and on the total; the planned
  pose at the trace's time stamps within the C0 path bound (`G64 P0.001`, √2·P) where the
  timing agrees. Differences are reported per line, not hidden.
- **Material.** The 2D material at the end of playback equals the readback simulation's
  result; at each operation boundary it equals that operation's stage; the removed
  volume matches Pappus on the bench closed forms.
- **3D poses.** The machine pose at `t` equals the C1 twin pose (Vismach within 2 µm) for
  the same axis values.
- **Clock.** With a fake clock: at ×1, simulated time equals wall time; at ×k, k times;
  pause holds `t`; steps land on block boundaries. No wall-clock reads in the core.
- **Usability.** A short ISO 9241-11 task test (start, pause at the first parting move,
  slow down, switch to 3D) as in the setting-tips plan.
- **Performance.** Frame time within the backlog 8 budgets at 60 fps for the 2D view and
  the 3D machine on the reference laptop and in the browser; the full 107-part assembly
  is drawn from decimated display meshes, never the B-rep.

## Phases

Each phase ends with its gate green, a render or a short screen recording, and a merge.

| Phase | Work | Gate |
|---|---|---|
| P0 Timeline | `intuicam-nc::playback`: `Timeline::from_program(program, machine)` with per-block start, duration, profile; `pose_at(t)`, `block_at(t)`, operation spans; both setups | closed forms; total = `estimate_cycle_time`; line start times vs recorded LinuxCNC traces |
| P1 Clock and controls | app-side clock (speed steps, pause, steps, seek), transport bar and time bar replace the scrubber; keyboard shortcuts; G-code tab follows the current line | fake-clock tests; every control by keyboard; ×1 = real time |
| P2 2D playback | whole-job lathe view with incremental material removal, tool + holder at the pose, live readouts | material at the end and at each boundary = readback simulation; Pappus |
| P3 3D playback on the machine | ModuLathe v2 meshes in the app (decimated, grouped), carriage / cross slide / spindle driven by the pose, revolved in-process stock, 2D/3D switch on one clock | poses = C1 twin; frame budget (backlog 8) |
| P4 Findings on the timeline | release-gate, readback, collision (C3) and `verify` (C5) findings as markers; optional pause at each; click a marker to jump | the C3 sabotage corpus stops at every case's line |
| P5 Recorded runs | play a LinuxCNC trace (`verify --trace`, sim repo) as the source; planned vs run side by side or overlaid | C2 trace material = readback within 0.3 µm as today |
| P6 Other hosts | the same timeline and views in the web build and IntuiGUI (shared `intuicam-view`); touch controls with backlog 11 | identical frames for the same `t` on native and wasm |

Status (2026-12-14, branch `feature/machining-playback`): P0–P5 built. P5 plays a trace
picked with "Play a LinuxCNC run…" (or given after the part on the command line), with
the work offset from a `<run>.g54` next to it or the twin's work zero; the recorded
collar shaft run ends at the readback material within 1.43 µm (the `G64 P0.001` corner
bound √2·P plus the 1 µm join tolerance; the 0.3 µm of C2 used no joining). Planned vs
run side by side or overlaid is still open.

Estimate: about 5–7 sessions to P4. P3 is the largest step (drawing a 107-part assembly
at 60 fps through egui's painter may need a GPU mesh path; measure first). Overlaps
backlog 8 (playback is a frame-time case), backlog 9 (C5 app action "Verify on
machine" can open playback at the first finding) and backlog 12 (tips on the controls).

## Open questions

- Should the 2D view also show the machine (slide outlines, chuck jaws, tailstock) or
  stay part-centred? Proposal: part-centred by default, machine outline as a toggle.
- Spindle display above a few hundred rpm: slowed down visibly (stroboscopic) or shown
  as a speed readout only.
- Max speed: ×100 is enough for a 20-minute job to run in 12 s; a "jump to next
  operation" covers longer ones.
