# IntuiCAM

**CNC turning CAM that is as easy to use as a 3D-printing slicer.**

Open a part, pick a material and a machine, and generate a lathe program — experimental preview, always verify before machining.

**[Try IntuiCAM in your browser](https://niklasdathe.github.io/IntuiCAM/)** (WebAssembly, runs locally in your browser — nothing is uploaded).

> **Experimental software — read the [Safety and Disclaimer](#safety-and-disclaimer) before use.** Do not run generated G-code on a physical CNC machine without independent simulation, dry-run verification, and operator supervision.

## Vision

Programming a lathe should not take a CAM expert. IntuiCAM reads a STEP file, finds
the spindle axis, chooses the bar stock, plans every operation (facing, drilling,
roughing, finishing, grooving, threads, parting off), checks every move in a
simulation and posts G-code, without a single manual step.

The ambition is process-reliability-aware CAM: predict not only where the tool
moves but what happens at its edge. IntuiCAM should anticipate chip shape and
breakability, reduce the risk of long stringy chips and bird's nests, and choose
cutting conditions that balance chip evacuation, accuracy, stability, tool life
and cycle time. The digital twin should respond as settings change, without
perceptible waiting; uncertain or unvalidated predictions must be explicit.
See the [chip-control vision and research plan](docs/plans/chip-control.md).

The program is not the goal, the finished part is. IntuiCAM is to keep a lasting record of
each part (what is wanted, what should be there, what was measured) and plan from it until the
part is right: see the [product vision](https://github.com/niklasdathe/IntuiDATHE/blob/main/docs/vision.md) and its share here in the
[roadmap](docs/roadmap.md#direction-since-january-2027-the-part-at-the-centre).

Four principles guide it:

- **Correct by reference.** Every result is checked against an outside authority: an
  ISO standard, a closed-form result, a known working implementation such as
  LinuxCNC, or trusted published data. The release gate is designed to block programs
  with detected gouges or collisions, though software checks are a design aid and never
  replace operator verification.
- **Machine-aware.** The plan models the real machine — travel, chuck, turret, tool
  holders, spindle power — aiming to catch machine-limit issues before a program
  reaches the lathe.
- **Process-aware and instant.** Use stock-aware cutting physics and actual insert
  and material data to predict chip formation and optimise reliable machining,
  with lightweight cached models and interactive visualization. Never mistake
  a prediction for a safety guarantee.
- **Closed loop.** In the long run IntuiCAM connects to the machine: it probes, measures,
  compares prediction with reality, and learns from every part, while the controller
  stays in charge of safety.

Pure Rust, built on [solidcore](https://github.com/tangency-labs/solidcore). Runs on
Windows, macOS, Linux and in the browser (WebAssembly).

## Screenshots

The app's screenshots show the default machine, the Intui lathe with its 1.5 kW spindle and
eight-tool turret, with the Paulimot 12 mm set plus MK2/ER drills. The machine model, the
back turning drawing and the bench drawings show the ModuLathe v2.

**The machine as a native B-rep.** The complete ModuLathe v2, every part of the MIT
FreeCAD assembly, the 32 parts it leaves out (X stepper, display and electronics, head-to-bed
rods, spindle belt, tailstock quill, live centre and handwheel) and the chuck, read and
placed by IntuiCAM without a C++ kernel (`intuicam machine-model --full`); every upstream
part is within 1 % of Open CASCADE. Drawn from the 109 meshes of that export, as kept in
linuxcnc-lathe-sim, with the slides in the start pose
(`scripts/assembly_render/`).

![The ModuLathe v2 assembly as a native B-rep in the start pose](docs/images/modulathe-v2-assembly.png)

**Two sample parts that use every feature.** The app offers them until a part is open (Sample 1, Sample 2):
each a STEP file whose ISO 286 class comes in as semantic PMI, set up as a user would set
it up (`intuicam_project::samples`; saved as `.intuicam` projects next to the STEP files).
The **shaft** is made in two setups: a stepped blind bore (Ø12 then Ø8.5 drill), Ø20 k5
from the PMI, R1 roundovers, a DIN 76 undercut and M24×1.5 cut in setup 2 after the flip
into bored soft jaws, and an edited finishing feed. It is planned **with a warning**: its
k5 bearing seat is IT5, finer than finish turning holds, so the plan asks for a fine
finishing or grinding step. The **sleeve** has no warning of that kind: a stepped through bore
with M24×1 inside, a groove, chamfers on the front edges and on the back edge (made in
setup 2), Ø30 g6 from the PMI, an edited roughing depth, and a program of straight moves.
(`cargo run --release -p intuicam-cli -- plan assets/models/showcase_shaft.intuicam --multi-setup auto`;
the CLI's default single setup shows the shaft's back turning instead.) Both are also flagged
for needing more clamping force than the chuck gives with VDI 3106's safety factors.

![Sample 1, the shaft: setup 1 with its IT5 warning, and setup 2](docs/images/sample-shaft.png)

![Sample 2, the sleeve: both setups, with the clamping findings](docs/images/sample-sleeve.png)

**Pick a feature in 3D.** Open the collar shaft (`assets/models/collar_shaft.step`), click its Ø30 collar and choose an ISO 261
thread (M30×1.5-6g); the plan gains a threading pass with the LW1212R-04 60° holder and a DIN 76-1
run-out note, and every sharp edge is broken to ISO 13715.

![Part view: a picked cylinder threaded M30×1.5](docs/images/part-3d-thread.png)

**Every operation planned automatically, each one editable.** Select an operation to
see its passes in the lathe half-plane with the insert and its holder, and change its tool, vc, fn or ap in the Edit panel; every edit re-plans,
re-simulates and reads the program back. The simulation checks every cut: no gouge, 1.76 mm² of
material left, where no grooving blade fits the 3 mm groove.

![Toolpaths: rough turning with the Edit panel](docs/images/toolpath-edit.png)

**Bores from the drill up.** The threaded sleeve (`assets/models/threaded_sleeve.step`): Ø18 and Ø16 stub drills open the bore,
the SWUCR1012J06 boring bar roughs and finishes it. The set has no internal grooving
blade, so the 3 mm undercut is reported as not machined.

![Toolpaths: rough boring of the threaded sleeve](docs/images/toolpath-boring.png)

**Back turning with a left-hand tool.** Behind a Ø36 collar, right-hand tools leave
16.7 mm² on the face towards the chuck (top); a left-hand SCLCL1212-06 feeds towards the
tailstock and leaves 0.035 mm², the nose-radius corner `r²(1 − π/4)` (bottom).
(`cargo run --release -p intuicam-cam --example back_turning -- out/`)

![Back turning: right-hand tools only, then the left-hand pass](docs/images/back-turning.png)

**Partial parting off when the blade is too short.** With the Paulimot 12 mm set, the
QA1212R-03 blade reaches 13.9 mm but the Ø32 bar needs 16 mm: it plunges as deep as it
reaches, and the program is released with an orange warning that a Ø4.2 web remains at
z −60 to be sawn off by hand.

![Toolpaths: partial parting off with the Paulimot set](docs/images/partial-parting.png)

**Reaching into the machine.** On the Intui lathe an open lid ends any program, so a program
cannot wait while the operator changes a tool, moves the tailstock or pulls the bar out. It ends
there with a message saying what to do. Shut the lid and start the same program again: it goes on
from that step. It knows the step by its own number, the tool and where the slides stand; after
another program, or once Z was moved by 10 mm, it begins a new part. Machines without such a lid
wait with `M00`.

![A shaft turned in three starts, the tailstock moved between them](docs/images/issues/722/three-starts.png)

**Pulling the bar out against a stop.** With `--bar-stop` (the app: "Pull the bar out against
a stop") the program begins with the turret bringing a stop to where the bar's front has to be,
and ends there for the bar to be pulled out until it touches, and clamped: it then stands out of
the jaws as planned. The next start first compares where the stop stands and refuses if a hard
pull has pushed the slide by more than 0.05 mm. For the Intui lathe (T9 in station 5, a design),
in the first setup only. Where the turret would meet the parked tailstock, from about 175 mm of
part length on, the plan says so and the bar is set by measuring.

![The stop comes in, the bar is pulled out against it, the stop backs off](docs/images/issues/bar-stop/steps.png)

**Parting off in a program of its own.** `--part-off-separately` writes the parting cut as a
second program (`<name>_part_off.ngc`), so that the part can be scanned on its bar, on the
axis it was turned on, and corrected before it is cut off
([docs/job-handoff.md](docs/job-handoff.md)).

**G-code that has been read back.** The LinuxCNC program for the Intui lathe is parsed by an
independent reader and simulated again: 128 motions, no problems. The cycle time is 101 s;
the turret changes the tools without a stop.

![G-code view: read back and simulated, no problems](docs/images/gcode-verified.png)

**A test bench of generated parts.** `intuicam-bench` plans random parts, posts them for
Fanuc and LinuxCNC, reads the programs back and draws the chuck, the holders and the
deepest collision. Here on the ModuLathe chuck: left seed 5, a part that passes; right
seed 16, a known failure of the corpus, where the set's drills and boring bar cannot finish
the Ø10 blind hole and more material is left than the nose radius explains
(`cargo run --release -p intuicam-bench -- render --seed 16 --profile paulimot-ci --machine modulathe-v2 --out case.svg`;
the corpus itself stays on the generic Fanuc lathe).

![Bench renders: a passing part and a part with material left](docs/images/bench-renders.png)

The same programs run on a virtual LinuxCNC lathe (AXIS and Vismach) in
[linuxcnc-lathe-sim](https://github.com/niklasdathe/linuxcnc-lathe-sim).

**Light or dark, your colours.** The Theme menu switches between light, dark and the
system's choice; a theme file changes any colour ([`docs/theme.md`](docs/theme.md)).
IntuiGUI reads the same file, so both apps always look alike.

![The toolpath view in the dark theme](docs/images/theme/dark.png)

## Use it

Try the hosted web preview directly in your browser at **[niklasdathe.github.io/IntuiCAM](https://niklasdathe.github.io/IntuiCAM/)**, or build and run locally:

```bash
cargo run --release -p intuicam-app                                          # desktop app (with a SpaceMouse: docs/spacemouse.md)
cargo run --release -p intuicam-cli -- plan assets/models/collar_shaft.step -o part.nc
cargo run --release -p intuicam-cli -- verify part.step --machine modulathe-v2 --lathe-sim ../linuxcnc-lathe-sim --linuxcnc ../linuxcnc  # run it on the ModuLathe in LinuxCNC, one verdict
cargo run --release -p intuicam-cli -- compare-scan part.step --profile profile.json --svg scan.svg  # a profile measured by IntuiSCAN beside the plan (docs/scan-profile.md)
cargo run --release -p intuicam-cli -- scan-features profile.json     # an existing part, read from its scan alone (docs/rework.md)
cargo run --release -p intuicam-cli -- rework profile.json --chuck-face -50 --gripped 25 --set 2=19.6 -o part.ngc  # change it, cutting only the difference
cargo run --release -p intuicam-cli -- scan-stops part.step  # where that scan has to stop for form and run-out
cargo run --release -p intuicam-cli -- measurement-report part.step --watch scans/ --header report.toml  # a PDF measurement report for every scanned part (docs/measurement-report.md)
scripts/app_screenshot.sh out.png part.step                                   # screenshot of the app without a screen
cd crates/intuicam-app && trunk serve --release                               # web app (docs/web-app.md)
```

Prebuilt native binaries (Windows x86_64, macOS universal, Linux x86_64; unsigned, experimental) are attached to each tagged
[Release](https://github.com/niklasdathe/IntuiCAM/releases); builds of `main` (and manual runs) are in the artifacts of the
[Release workflow runs](https://github.com/niklasdathe/IntuiCAM/actions/workflows/release.yml).

## Roadmap

Full plan, with the reference each step is verified against: [`docs/roadmap.md`](docs/roadmap.md).

**Foundation**
- [x] STEP import, spindle axis, `(z, r)` profile, ISO 14649-12 features, EN 10060 stock
- [x] Automatic plan: facing, drilling, roughing, finishing, grooving, parting off
- [x] Metric threads (ISO 261 / ISO 965), fits (ISO 286), chamfers and edge breaks (ISO 13715)
- [x] ISO tool library (ISO 1832 inserts, ISO 5608 holders), cutting data, Ra = f²/(32·rε)
- [x] G-code post for Fanuc and LinuxCNC
- [x] Desktop, web, CLI and SolidCraft plugin

**Phase 1 — a production-safe two-axis program**
- [x] Release gate: no program with a critical finding leaves IntuiCAM
- [x] Program readback and simulation, verified against LinuxCNC's interpreter
- [ ] Tool assemblies with holders (turning holders done; drills, adapters, stations open)
- [x] Machine limits and LinuxCNC `.ini` / tool table import
- [ ] Editable operations and overrides
- [ ] Exact geometry kept (B-rep and PMI)
- [ ] Rest machining and back turning
- [x] Dimensional verification (ISO 286, ISO 2768, ISO 14253-1)

**Phase 2 — the real machine**
- [x] 3D machine assembly with turret-index, chuck and tailstock clearance
- [x] Dynamic cycle time, verified against LinuxCNC's trajectory planner
- [x] Spindle torque–speed envelope
- [x] Probing (`G38.2`–`G38.5`), verified against LinuxCNC

**Next**
- [ ] Phase 3 — process planning: multiple setups, workholding, tubes and hexagon stock
- [ ] Phase 4 — cutting physics: cutting forces, deflection, stability, tool life,
  [chip formation, chip-aware optimisation and evacuation risk](docs/plans/chip-control.md)
  (predictions before machine calibration; advisory until validated)
- [ ] Phase 5 — connected manufacturing: LinuxCNC telemetry, inspection reports (QIF)
- [ ] Phase 6 — advanced machines: C/Y axes, live tooling, sub-spindle
- [x] Native downloads for Windows, macOS and Linux; CI on every push

## Ecosystem

IntuiCAM is the CAM core of [IntuiDATHE](https://github.com/niklasdathe/IntuiDATHE),
which joins it with **IntuiGUI** (a Rust machine interface) and a **virtual LinuxCNC
lathe** for end-to-end testing.

## Docs

[`docs/standards.md`](docs/standards.md) — the standards IntuiCAM follows ·
[`docs/references.md`](docs/references.md) — every test reference and its status ·
[`docs/theme.md`](docs/theme.md) — the shared theme and its file

## Safety and Disclaimer

IntuiCAM is **experimental, pre-release software** provided strictly **"AS IS"**,
without warranty of any kind, express or implied, including but not limited to
warranties of merchantability, fitness for a particular purpose, accuracy, or
non-infringement.

CNC turning and metal cutting involve serious hazards, including high-speed rotating
machinery, sharp cutting tools, flying chips, tool breakage, machine crashes, severe
personal injury, death, and equipment or property damage. Built-in simulation,
readback, and clearance checks are simplified geometric/kinematic models and cannot
guarantee safe or collision-free machining. Note in particular that **Fanuc post-processor
output has not yet been verified against a real Fanuc control**.

Before running any generated G-code on a physical machine, the operator assumes sole
responsibility for independently verifying:

- All toolpaths, clearances (chuck, jaws, tailstock, turret indexing), and machine travel limits
- Tool geometry, nose radii, tool orientations, and controller tool-table offsets
- Workpiece setup and work zero (`Z0` on the finished front face, `X` in diameter mode)
- Spindle speed clamps, cutting speeds, feeds, and controller G-code dialect compatibility
- External simulation and an air-cut / dry-run in **single-block mode** with feed hold and E-stop ready

To the fullest extent permitted by applicable law, the authors and contributors shall
not be liable for any direct, indirect, incidental, special, exemplary, or consequential
damages, machine or property damage, or personal injury arising out of or in connection
with the use of this software or any G-code it produces.

## Licence

Proprietary, all rights reserved: see [`LICENSE`](LICENSE). No permission is given to use,
copy, modify or distribute IntuiCAM without the copyright holder's written permission.
Versions published before 12 December 2026 under MIT OR Apache-2.0 stay available under
those terms. Third-party material keeps its own licence: see
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
