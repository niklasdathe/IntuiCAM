# IntuiCAM

**CNC turning CAM that is as easy to use as a 3D-printing slicer.**

Open a part, pick a material and a machine, and get a lathe program you can trust.

## Vision

Programming a lathe should not take a CAM expert. IntuiCAM reads a STEP file, finds
the spindle axis, chooses the bar stock, plans every operation (facing, drilling,
roughing, finishing, grooving, threads, parting off), checks every move in a
simulation and posts G-code, without a single manual step.

Three principles guide it:

- **Correct by reference.** Every result is checked against an outside authority: an
  ISO standard, a closed-form result, a known working implementation such as
  LinuxCNC, or trusted published data. A program with a known gouge or collision is
  never released.
- **Machine-aware.** The plan knows the real machine: travel, chuck, turret, tool
  holders, spindle power, so the program that leaves IntuiCAM runs on the lathe.
- **Closed loop.** In the long run IntuiCAM connects to the machine: it probes, measures,
  compares prediction with reality, and learns from every part, while the controller
  stays in charge of safety.

Pure Rust, built on [solidcore](https://github.com/tangency-labs/solidcore). Runs on
Windows, macOS, Linux and in the browser (WebAssembly).

## Screenshots

**Pick a feature in 3D.** Click the Ø30 collar and choose an ISO 261 thread
(M30×1.5-6g); the plan gains a threading pass with a 60° insert. The Ø20 seat
carries an ISO 286 h6 fit, and every sharp edge is broken to ISO 13715.

![Part view: a picked cylinder threaded M30×1.5](docs/images/part-3d-thread.png)

**Nine operations, planned automatically.** The roughing passes in the lathe
half-plane, with the CNMG insert in position. The simulation checks every cut:
gouge 2·10⁻⁶ mm² (rounding), 0.054 mm² of material left.

![Toolpaths: rough turning in the lathe half-plane](docs/images/toolpath-roughing.png)

**G-code that has been read back.** The posted program is parsed by an independent
reader and simulated again: 200 motions, no problems. The cycle time is 76 s.

![G-code view: read back and simulated, no problems](docs/images/gcode-verified.png)

## Use it

```bash
cargo run --release -p intuicam-app                                          # desktop app
cargo run --release -p intuicam-cli -- plan assets/models/collar_shaft.step -o part.nc
cd crates/intuicam-app && trunk serve --release                               # web app
```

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
- [ ] Phase 4 — physics after measurements: cutting forces, deflection, stability, tool life
- [ ] Phase 5 — connected manufacturing: LinuxCNC telemetry, inspection reports (QIF)
- [ ] Phase 6 — advanced machines: C/Y axes, live tooling, sub-spindle
- [ ] Native downloads for Windows, macOS and Linux; CI on every push

## Ecosystem

IntuiCAM is the CAM core of [IntuiDATHE](https://github.com/niklasdathe/IntuiDATHE),
which joins it with **IntuiGUI** (a Rust machine interface) and a **virtual LinuxCNC
lathe** for end-to-end testing.

## Docs

[`docs/standards.md`](docs/standards.md) — the standards IntuiCAM follows ·
[`docs/references.md`](docs/references.md) — every test reference and its status

## Licence

Not settled yet. The crate manifests declare `MIT OR Apache-2.0`.
