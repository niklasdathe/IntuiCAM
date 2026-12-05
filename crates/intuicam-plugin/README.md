# intuicam-plugin

IntuiCAM inside [SolidCraft](https://github.com/tangency-labs/solidcraft): an exporter plugin
that writes a lathe program for a turned body of the open design. **File › Export › Lathe
program, Fanuc (.nc)** or **LinuxCNC (.ngc)** shows a form (material, machine, roughness Ra,
ISO 2768-1 class, bar diameter, metric threads such as `M20x1.5`, ISO 286 fits such as
`Ø20 h6`), then saves the program.

The plugin reads the body with SolidCraft's read-only `model.mesh` command and runs the same
pipeline as the IntuiCAM app and CLI (`intuicam-project`'s `Job`). It reaches no files: the
app writes the bytes it returns.

## Build

```bash
cargo install wasm-tools
crates/intuicam-plugin/build-package.sh
solidcraft-cli plugin check crates/intuicam-plugin/package/intuicam-lathe
solidcraft-cli plugin test crates/intuicam-plugin/package/intuicam-lathe --require-cases
```

Install the folder's `plugin.json` and `intuicam-lathe.wasm`, zipped, with **Preferences ›
Plugins › Install plugin…**.

`wit/plugin.wit` is SolidCraft's plugin interface (`craft:plugin@0.2.0`), copied from
SolidCraft's `crates/craft-plugin/wit/plugin.wit`.

## Tests

- `cargo test -p intuicam-plugin`: the export path natively (the program equals the job's;
  placing the part elsewhere in the design does not change it; options and errors; the
  manifest's form matches the options).
- `tests/` in the package: SolidCraft's own `plugin test` runs the component on real designs
  through `file.export`.

Checked against SolidCraft 0.55 (`solidcraft-cli` built from source):

- `plugin check`: no problems. The limits stay within SolidCraft's default ceilings
  (128 MiB, 30 s guest time), so installing asks for nothing extra.
- `plugin test --require-cases`: 8 of 8 cases pass (both slots on the sample part, an
  M20x1.5 thread, Ø20 h6 and Ø12 H7 fits, an empty design, a bad option, a bad thread
  designation, a bad fit).
- With `fits: "Ø20 h6, Ø12 H7"`, the program SolidCraft exports finishes them to
  Ø19.9935 and Ø12.009, the middles of their ISO 286-2 zones.
- With `threads: "M20x1.5"`, the program SolidCraft exports has the same 7 G33 passes as the
  native export.
- The program exported from SolidCraft equals `intuicam plan` on the same STEP file up to
  tessellation: SolidCraft meshes the B-rep itself, so a few coordinates differ by 0.001 mm
  and one collinear point on a straight cut is extra or missing. The program name is the
  body's name (`COLLAR SHAFT`) instead of the file's (`COLLAR_SHAFT`).
- Its LinuxCNC program runs through LinuxCNC's own interpreter (`rs274`) without error, to
  `PROGRAM_END`.
