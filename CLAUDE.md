# IntuiCAM — working rules

## Rule 1: every test is anchored to an outside authority

Always test against **a standard, a known working implementation, or a source
that holds a lot of trust**. A test that only checks the code against the
author's own expectations is not enough.

Acceptable references, in order of preference:

1. **Standards** — ISO 1832 (insert codes), ISO 5608 (holder codes),
   ISO 513 (material groups), ISO 21920 (roughness), ISO 6983 (G-code),
   ISO 14649-12 (turning features and workingsteps), ISO 10303 (STEP test files).
2. **Closed-form / analytic results** — e.g. Pappus volume of a revolved
   section, the kinematic roughness `Ra = f²/(32·r)`, exact intersections.
3. **Known working implementations**, compared differentially on the same
   input — LinuxCNC (G70/G71 lathe cycles, `sim` configs), LibLathe,
   solidcore's own measuring ops. Licences are respected: compare *outputs*,
   never copy GPL code.
4. **Trusted published data** — manufacturer handbooks (Sandvik Coromant,
   Kennametal, ISCAR) and textbook tables (Kienzle `kc1.1`/`mc`), with the
   edition/page cited.

How to apply it:

- Each test names its reference in a comment (`// Reference: ISO 1832:2017 §4`).
- Expected values come from the reference, not from running the code.
- A test that needs something from outside (LinuxCNC, the simulator, a file) is marked
  `#[ignore = "needs X"]` and fails when it is run without X; it never returns early. The CI
  step that has X runs it with `-- --include-ignored`.
- Where no outside reference exists, say so in the test and keep it a
  regression test; open an item in `docs/references.md` to find one.
- Reference data files live under `tests/reference/` with a `SOURCE.md`
  that records where each file came from and its licence.

## Rule 2: follow official standards wherever possible

Use ISO, EN and DIN standards for design, naming, symbols, coordinate
conventions, data tables and file formats, not only in tests. Before inventing
a convention, look up the governing standard (map in `docs/standards.md`) and
use its terms; cite standard and clause in the doc comment. Where a standard is
paywalled and its values cannot be checked, mark them **unverified** instead of
guessing. Where no standard exists, say so.

## Architecture

- `intuicam-geom`, `-tooling`, `-analysis`, `-cam`, `-post`, `-project` form a
  host-independent core: no threads, clocks or file I/O, so it builds for
  `wasm32-unknown-unknown` unchanged.
- STEP import, tessellation and B-rep work reuse solidcore crates
  (`solidcore-step`, `-tess`, `-ops`, `-record`) via `intuicam-io`.
- Front ends (app, CLI, SolidCraft plugin) are thin.
- **Four-repo boundary**: `IntuiCAM` stays pure Rust (proprietary, all rights reserved; see `LICENSE`) with zero heavy
  non-Rust simulator baggage (only minimal text `.ini`/headless fixtures or CI-fetched
  external oracles; no Vismach models, large machine meshes, or Docker images). Rust
  `IntuiGUI` shares `IntuiCAM`'s 3D viewport/kinematic crates over a thin local IPC/HAL
  bridge; the full visual virtual LinuxCNC machines (ModuLathe v2, 6-station desktop
  turret lathe, Vismach, AXIS/QtDragon/Gmoccapy configs) live in a standalone virtual
  LinuxCNC repo, and `IntuiDATHE` composes all three as submodules.

## Lathe conventions

- Axes per ISO 841 / DIN 66217: `Z` along the spindle, positive away from the
  workpiece (towards the tailstock); `X` radial, positive away from the axis.
  Work zero on the finished front face, so the part lies in `z ∈ [-L, 0]`.
- Profiles are `(z, r)` polylines; G-code `X` is a diameter.
- Tool angles per ISO 3002-1 (κr, εr, κr', rε), named after ISO 13399 symbols
  (`KAPR`, `EPSR`, `RE`).

## Working agreements (for every session)

- **Pure Rust in every shipped build**: no Open CASCADE or other C++ kernel in the
  app, CLI, plugin or web bundle. Open CASCADE may be used offline as a reference only.
- **Licensed standards**: copies of ISO/DIN texts the owner provides are for checking
  values only. Never commit the PDFs, their text or their tables; values transcribed
  into code, with the clause cited, are fine.
- **Third-party models and photos stay out of the repository**: the Haas Desktop
  Lathe STEP model (tests read it from `INTUICAM_HAAS_STEP` and are ignored by default) and
  the seller's photo of the Paulimot set (only the numbers measured on it are in
  `tests/reference/tooling/`).
- **GPL implementations** (LinuxCNC) are compared by output only, never copied.
- **Commits** are authored as the repository owner, with no assistant names,
  `Co-Authored-By` or session trailers in messages. No pull request unless asked.
  Never force-push or rewrite pushed history without the owner's go-ahead.
- Build component by component; verify each against its reference before the next;
  commit and push at each verified step. Show visual results as rendered images.
- Open work and its order: `docs/roadmap.md` (Status and Backlog).
