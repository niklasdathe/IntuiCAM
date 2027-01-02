# Job hand-off to the machine screen

IntuiCAM hands a job to the machine screen (IntuiGUI) as plain files in one folder: the
posted programs and a small JSON manifest beside them, `<name>.intuijob`. The manifest
carries what IntuiCAM's checks found, so the screen can refuse to start a program while
a critical finding stands (IntuiCAM issue #343; IntuiGUI roadmap 3.3 and 5.5, issue
IntuiGUI #53).

```
flange.ngc          program, setup 1 (G54)
flange_op2.ngc      program, setup 2 (G55), when the part is turned round
flange_part_off.ngc parting off, when that is a program of its own (below)
flange.intuijob     the manifest
```

Write it with the CLI:

```
intuicam plan flange.step --output flange.ngc --job flange.intuijob [--multi-setup auto]
```

or from code with `Job::manifest` / `Job::multi_setup_manifest`
(`intuicam-project::handoff`). The format lives in the crate `intuicam-job` (serde and
SHA-256 only, no CAM code, builds for wasm), which IntuiGUI depends on.

Version 3, which also says which surface each program line cuts, is described with the
`.intui` format in [format/README.md](format/README.md#the-job-file-version-3) and not built yet.

## What the manifest holds

| Field | Meaning |
|---|---|
| `format`, `version` | `"intuicam-job"`, `2`. The version changes with every change of the format, and a reader takes only its own: after a move to another version the job is posted again. |
| `generator`, `part`, `machine`, `material` | For people and for matching the machine. |
| `findings` | Findings about the job as a whole (clamping, the turn-round between setups). They gate every setup. |
| `setups[]` | The programs in the order they run: one per clamping, or two where parting off is a program of its own. |
| `setups[].number` | `1` for the first clamping, `2` after the part is turned round. |
| `setups[].step` | `turning` or `parting_off` where a clamping has two programs; `whole` when the program is all of it. |
| `setups[].work_offset` | `G54` … `G59` (ISO 6983-1) the program selects, or `null`. |
| `setups[].program` | `file` (name beside the manifest), `sha256` (FIPS 180-4, lower-case hex of the file's bytes), `bytes`, `dialect`. |
| `setups[].blank` | What the setup starts from, in words. |
| `setups[].clamping` | The same in numbers (mm; `z` in program coordinates): `diameter_mm`, `bore_mm`, `length_mm`, `stick_out_mm`, `front_z_mm` (raw front end), `jaw_face_z_mm`; `stop` (`tool`, `loose_stick_out_mm`) when the program begins by pulling the bar out, `tailstock` (`reading_mm`, `quill_out_mm`, `supports`) where its place is known. |
| `setups[].work_mm` | The work as the program finds it (bar, part turned round, part left on its bar), clamped end included: one outline `[[z, r], …]` for each piece, `r` a radius, in program coordinates. |
| `setups[].tools[]` | `number`, `name`, `nose_radius_mm` (ISO 13399 `RE`), LinuxCNC lathe `orientation`, and `outline_mm`: what of the tool cuts, `[[z, r], …]` about the programmed point. With `work_mm` a screen can show the part as it is cut. |
| `setups[].cycle_time_s` | Planned cycle time. |
| `setups[].released_unverified` | Written although a finding is critical, because the user released it on purpose. |
| `setups[].findings[]` | `source` (`plan`, `readback`, `setup`), `severity` (`info`, `quality`, `incomplete`, `critical`), `message`, and `action` where the operator can do something: `when` (`before`, `during`, `after` the run) and `text`. |

## Turn, scan, part off

A part made in one setup from the bar can only be scanned while the bar holds it. With
`--part-off-separately` (the app: "Measure, then part off", on from the start for a machine
with a scanner; `Settings::part_off_separately`) the parting cut goes into a second program:

![One program, or two with the scan between them](images/issues/552/turn-scan-part-off.png)

- `flange.ngc` does everything else and leaves the finished part on its bar; a tailstock
  centre is backed off at its end.
- `flange_part_off.ngc` starts by itself: modes, work offset, tool, speed. Where the blade
  shares its turret station with another tool, it stops first and asks for the blade.
- Each is read back, simulated and released on its own; the second starts from the material
  the first leaves. A critical finding of the plan blocks both.
- `Manifest::parted_off_by` and `Manifest::runs_after` name the other program. The gate does
  not know what has run: the screen has to see to the order.

A part made in two setups is not split: it stands finished in the jaws after setup 2.

## The gate

`Setup::gate(program_bytes, job_findings)` (`intuicam-job`) decides, and the screen
uses exactly this function:

- **Blocked** when the file's SHA-256 differs from the manifest (the program was edited
  or replaced after the check), or when any critical finding stands for the setup or
  the job. A program released unverified is still blocked at the machine: releasing it
  is a choice to write the file, not to run it.
- **Clear** otherwise, with the worst finding (quality, incomplete or info) for the
  screen to show.

The severities and the rule are those of the release gate (`intuicam_project::release`,
roadmap phase 1, after ISO 12100); `tests/handoff.rs` in `intuicam-project` checks that
the manifest blocks exactly what the release gate refuses. The gate is an operator aid,
not a safety function: limits, E-stop and feed hold stay with the controller and the
hardware.

No standard describes the hand-off of a checked CAM job to a machine screen; ISO 14649
(STEP-NC) carries the process, not the verdict of a check. The format is IntuiCAM's own.
