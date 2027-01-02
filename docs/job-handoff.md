# Job hand-off to the machine screen

IntuiCAM hands a job to the machine screen (IntuiGUI) as plain files in one folder: the
posted programs and a JSON job file beside them, `<name>.intuijob`. It
carries what IntuiCAM's checks found, so the screen can refuse to start a program while
a critical finding stands (IntuiCAM issue #343; IntuiGUI roadmap 3.3 and 5.5, issue
IntuiGUI #53).

```
flange.ngc          program, setup 1 (G54)
flange_op2.ngc      program, setup 2 (G55), when the part is turned round
flange_part_off.ngc parting off, when that is a program of its own (below)
flange.intuijob     the job file
```

Write it with the CLI:

```
intuicam plan flange.step --output flange.ngc --job flange.intuijob [--multi-setup auto]
```

or from code with `Job::job_file` / `Job::multi_setup_job_file`
(`intuicam-project::handoff`). Reading and writing it is in the crate `intui-model` (`Job`; no
CAM code, builds for wasm). Its fields are described with the `.intui` format in
[format/README.md](format/README.md#the-job-file-version-3). A reader takes its own version
only: after a move to another version the job is posted again.

## Which line makes which surface

For every line of a program the job file names the step it was written for, the surfaces it
gives their final shape, and the ones it only comes near to (roughing). So a size that came out
wrong leads to the lines that cut it, and the other way round.

![The surfaces of a part and the lines that finish them](images/issues/755/lines-and-surfaces.png)

The post does not claim this. It is worked out from the program after it was read back
(`intuicam-nc::surface_map`): a line finishes a surface where the outline of the tool touches
the finished shape. The step alone comes from the post. That gives three checks:

- **No line gives a surface its final shape** (incomplete): an undercut no tool reaches, a bore
  no drill fits.
- **A line finishes a surface its operation was not planned to** (quality).
- **The planned shape does not have a surface of the drawing** (quality), for example a narrow
  ring that the broken edges beside it use up.

A cylinder also gets the diameter the last cut over it leaves, to compare with what is measured.

It works for threads (`G33`, `G76`) and for a program somebody else wrote, when the drawing is
there. `G70` to `G72` and `G41`/`G42` are not read yet
([#604](https://github.com/niklasdathe/IntuiCAM/issues/604)).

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
- `intui_model::Job::parted_off_by` and `runs_after` name the other program. The gate does
  not know what has run: the screen has to see to the order.

A part made in two setups is not split: it stands finished in the jaws after setup 2.

## The gate

`intui_model::Job::gate(file, program_bytes)` decides, and the screen
uses exactly this function:

- **Blocked** when the file's SHA-256 differs from the job file's (the program was edited
  or replaced after the check), or when any critical finding stands for the program or
  the job. A program released unverified is still blocked at the machine: releasing it
  is a choice to write the file, not to run it.
- **Clear** otherwise, with the worst finding (quality, incomplete or info) for the
  screen to show.

The severities and the rule are those of the release gate (`intuicam_project::release`,
roadmap phase 1, after ISO 12100); `tests/handoff.rs` in `intuicam-project` checks that
the job file blocks exactly what the release gate refuses. The gate is an operator aid,
not a safety function: limits, E-stop and feed hold stay with the controller and the
hardware.

No standard describes the hand-off of a checked CAM job to a machine screen; ISO 14649
(STEP-NC) carries the process, not the verdict of a check. The format is IntuiCAM's own.
