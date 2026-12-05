# intuicam-plugin

IntuiCAM inside [SolidCraft](https://github.com/tangency-labs/solidcraft): an exporter plugin
that writes a lathe program for a turned body of the open design. **File › Export › Lathe
program, Fanuc (.nc)** or **LinuxCNC (.ngc)** shows a form (material, machine, roughness Ra,
ISO 2768-1 class, bar diameter), then saves the program.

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
