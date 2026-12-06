# IntuiCAM

**CNC turning CAM that is as easy to use as a 3D-printing slicer.** Open a part, pick a
material and a machine, and get a lathe program: IntuiCAM finds the spindle axis,
chooses the bar stock, plans facing, drilling, roughing, finishing, grooving, metric
threads and parting off, finishes toleranced diameters (ISO 286 fits such as Ø20 h6,
given in the app or read from the STEP file's PMI) to the middle of their zone, breaks
every sharp edge (ISO 13715, 0.2 mm by default) and cuts the chamfers you pick, checks
every move in a simulation, and posts G-code for Fanuc or LinuxCNC. Tools come from a
library: the first is Paulimot's nine-piece 12 mm set of ISO toolholders with
indexable inserts, the second a generic 25 mm turret with drills and boring bars.

IntuiCAM is written in Rust. Its geometry engine is
[solidcore](https://github.com/tangency-labs/solidcore) (STEP, B-rep, tessellation).
It runs natively on Windows, macOS and Linux and in the browser (WebAssembly).

> **Status:** early development. The pipeline from STEP file to G-code works and is
> tested. The app is a first version.

## Use it

```bash
# the desktop app (opens with a sample part; two samples are bundled). In its Part
# view, click a cylinder to thread it, an edge or a conical face to chamfer it.
cargo run --release -p intuicam-app

# the command line
cargo run --release -p intuicam-cli -- plan assets/models/collar_shaft.step -o part.nc
cargo run --release -p intuicam-cli -- plan part.step --machine bench-linuxcnc --ra 0.8 \
    -o part.ngc --tool-table tool.tbl
cargo run --release -p intuicam-cli -- plan part.step \
    --machine-ini sim/linuxcnc/bench-linuxcnc.ini -o part.ngc --tool-table tool.tbl
cargo run --release -p intuicam-cli -- plan part.step --thread M20x1.5 -o part.nc
cargo run --release -p intuicam-cli -- plan assets/models/threaded_sleeve.step \
    --thread M24x1.5-6H -o sleeve.nc
cargo run --release -p intuicam-cli -- plan assets/models/collar_shaft.step \
    --fit "Ø20 h6" --fit "Ø12 H7" -o part.nc
cargo run --release -p intuicam-cli -- plan assets/models/collar_shaft.step \
    --chamfer z-30:d30:0.5 --edge-break 0.3 -o part.nc   # 0 turns the edge break off
cargo run --release -p intuicam-cli -- tools     # the tool libraries
cargo run --release -p intuicam-cli -- plan assets/models/collar_shaft.step \
    --tools generic-25mm -o part.nc               # drills and boring bars for the bore

# the web app (needs `cargo install trunk`)
cd crates/intuicam-app && trunk serve --release

# the SolidCraft plugin (needs `cargo install wasm-tools`)
crates/intuicam-plugin/build-package.sh
```

In [SolidCraft](https://github.com/tangency-labs/solidcraft), the plugin adds **File › Export ›
Lathe program** (Fanuc `.nc`, LinuxCNC `.ngc`) for a turned body of the open design; see
[`crates/intuicam-plugin`](crates/intuicam-plugin/README.md).

## How it is built

```
          ┌──────────── front ends (thin) ─────────────┐
          │ intuicam-app (egui, desktop + web)         │
          │ intuicam-cli                               │
          │ intuicam-plugin (SolidCraft exporter)      │
          └──────────────────┬─────────────────────────┘
                             │
intuicam-io ── STEP via solidcore-step/-tess/-ops, STL
                             │
intuicam-project ── job pipeline (analyse → plan → post, cached), project files
   │
   ├─ intuicam-analysis   axis, setup, (z, r) profile, ISO 14649-12 features, EN 10060 stock
   ├─ intuicam-tooling    ISO 1832 inserts, ISO 5608 holders, ISO 513 materials,
   │                      machines, cutting data (Kienzle, Ra = f²/32rε), ISO 2768 / ISO 286
   ├─ intuicam-cam        configuration-space toolpaths, operation planner, 2D simulation
   ├─ intuicam-post       ISO 6983 G-code: Fanuc (system A) and LinuxCNC
   └─ intuicam-geom       lathe-plane geometry and meshes
```

The core crates have no threads, clocks or file I/O, so the same code runs on the
desktop, in the browser and inside a host application.

## Correctness

Each test is anchored to an outside reference: a standard, a closed-form result, a known
working implementation, or trusted published data. Examples:

- G-code is run through **LinuxCNC's own interpreter**, and every commanded position is
  compared with the plan, arcs (G02/G03) included: their centre and direction as
  LinuxCNC reads them must follow the planned path within 3 µm.
- Roughing is compared with **LinuxCNC's G71 cycle** on the same profile, and threading
  passes with its **G76 cycle**, move for move.
- Threads follow **ISO 68-1, ISO 261, ISO 965-1 and DIN 13-1**: the crest is turned to
  d + es and the passes go to the depth h3; internal threads are bored to D1 + EI and cut
  to 5/8·H.
- Fits follow **ISO 286-1**: the limit deviations of 34 letters are compared with the
  5904 values printed in ISO 286-2, and a fitted cylinder is finished to the middle of
  its zone. Classes in a STEP file's semantic PMI are read from a file written by
  **Open CASCADE**'s AP242 writer.
- STEP import is checked against **Pappus's theorems** and against **solidcore's exact
  B-rep volumes**.
- Material left in corners is checked against the **closed-form area** of a radius in a
  corner.
- Surface finish follows the kinematic roughness **Ra = f²/(32·rε)**.

- The **bench** (`intuicam-bench`) runs the whole workflow on hundreds of generated
  turned parts, each built with its ground truth: the section read back from STEP is
  compared with the constructed one, its volume with **Pappus's theorem**, the features
  with the constructed **ISO 14649-12** features, and the simulated cuts with the
  finished section, material hit by rapids and the closed-form corner areas.

  Its robustness run feeds the workflow broken STEP and STL files (truncated, random
  bytes, missing or cyclic references, NaN and huge numbers, plus mutated copies of
  generated parts), broken meshes (open, inverted, degenerate, non-finite) and solids
  that are not turned parts (a cube, eccentric steps, crossed shafts, a flat, a closed
  cavity). Each must end in a clear error or in a program whose simulation is clean,
  and the doubtful ones must be refused or carry a warning. Analysis warnings are shown
  in the app and the CLI, and written into the program's header.

  ```bash
  cargo run --release -p intuicam-bench -- run --count 300 --out report.json
  cargo run --release -p intuicam-bench -- part 42     # bench-42.step and bench-42.svg
  cargo run --release -p intuicam-bench -- robust --mutants 1000
  ```

Programs are released only when the simulation is clean: a plan with a gouge or a rapid
through material is not exported. Released on purpose (`--release-unverified`), it names
the problems in its header and stops with `M00` before its first move.

[`docs/roadmap.md`](docs/roadmap.md) is the plan towards a machine-aware, closed-loop
system, with the outside reference each step is verified against.
[`docs/references.md`](docs/references.md) lists every reference and its status, and
says which tables are still **unverified**. [`docs/standards.md`](docs/standards.md)
maps the standards that IntuiCAM follows: ISO 841 axes, ISO 3002-1 tool angles,
ISO 13399 symbols, ISO 6983 G-code, ISO 14649 features and others.

## Ecosystem

IntuiCAM is part of a four-repository modular architecture:

- **IntuiCAM** (this repo, `MIT OR Apache-2.0`, pure Rust): host-independent CAM core,
  2D/3D turning simulation, G-code post and readback; free of heavy non-Rust simulator
  baggage.
- **IntuiGUI** (being rewritten in Rust): shares IntuiCAM's 3D viewport and kinematic
  crates and connects to LinuxCNC strictly over a thin local IPC/HAL bridge.
- **Standalone virtual LinuxCNC repo** (community-usable): owns the full virtual
  ModuLathe v2 and 6-station desktop turret lathe machines, modular HAL simulation,
  Vismach 3D models, standard `AXIS`/`QtDragon`/`Gmoccapy` configs, and headless CI
  runners compatible with standard LinuxCNC setups.
- **[IntuiDATHE](https://github.com/niklasdathe/IntuiDATHE)**: umbrella repository
  composing IntuiCAM, IntuiGUI, and the standalone virtual LinuxCNC repo as submodules
  for end-to-end CAM → GUI → LinuxCNC integration and testing.

## Licence

Not settled yet. The crate manifests declare `MIT OR Apache-2.0`, and the earlier C++
project was announced as MIT, but the repository has no licence file yet.
