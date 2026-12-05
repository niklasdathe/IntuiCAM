# Reference data

Every file here comes from an outside authority (see CLAUDE.md, rule 1). Each entry
records where it came from and its licence.

## `linuxcnc/g71_stepped_shaft.ngc`, `linuxcnc/g71_stepped_shaft.canon`

- **What:** a G71 roughing cycle on a stepped shaft (Ø20 × 20, Ø26 × 20 from a Ø32
  bar; D 0.2, I 2, R 0.5) and the canonical machine commands LinuxCNC's interpreter
  produces for it.
- **Source:** the `.ngc` program was written for IntuiCAM (MIT OR Apache-2.0). The
  `.canon` file is the output of LinuxCNC's standalone interpreter `rs274 -g`,
  LinuxCNC 2.10.0~pre2, commit `f6d2c4efbe7be7a5d8fd3aef4f9cd42fc2ee022f`
  (https://github.com/LinuxCNC/linuxcnc), with the sequence-number columns removed.
- **Licence:** LinuxCNC is GPL-2.0; this file is program *output* (machine commands
  for our input), not LinuxCNC code. No LinuxCNC code is used by IntuiCAM.
- **Note:** LinuxCNC's G71 emits no cuts under `G95` (feed per revolution) in this
  version, so the program uses `G94`; only the geometry is compared.
- **Regenerate:** `rs274 -g g71_stepped_shaft.ngc | awk '{$1="";$2=""; sub(/^  /,""); print}'`
  (see `docs/references.md` for building `rs274`).

## `linuxcnc/g76_*.ngc`, `linuxcnc/g76_*.canon`

- **What:** three G76 threading cycles in diameter mode (`G7`) and the canonical machine
  commands LinuxCNC's interpreter produces for them: `g76_external_m20` (M20×2.5-6g
  external, R 2, Q 29.5, H 1), `g76_internal_m24` (M24×1.5-6H internal, R 1.5, Q 29.5,
  H 2), `g76_external_m10_radial` (M10×1.5-6g external, R 1, Q 0, H 0).
- **Source:** the `.ngc` programs were written for IntuiCAM (MIT OR Apache-2.0); their
  words are the thread's crest, depth (ISO 68-1 / DIN 13-1) and the cycle's settings. The
  `.canon` files are the output of LinuxCNC's standalone interpreter `rs274 -g`, LinuxCNC
  commit `f6d2c4efbe7be7a5d8fd3aef4f9cd42fc2ee022f`, with the sequence-number columns
  removed.
- **Licence:** as above: program output for our input, no LinuxCNC code.
- **Regenerate:** `rs274 -g g76_external_m20.ngc | awk '{$1="";$2=""; sub(/^  /,""); print}'`
  (likewise for the others).

## `step/collar_shaft_fits_occt.step`, `step/write_fits.py`

- **What:** the collar shaft (`assets/models/collar_shaft.step`) as an AP242 file with
  semantic PMI: a diameter dimension with the ISO 286 class h6 on each of the two
  cylindrical faces of its Ø20 shaft, and one with H7 on its Ø12 bore
  (`dimensional_size` 'diameter', `limits_and_fits`, `plus_minus_tolerance`).
- **Source:** written by Open CASCADE 8.0's STEP translator (`STEPCAFControl_Writer`
  with GD&T, through the `cadquery-ocp` 8.0.1.1 Python binding from PyPI) with
  `write_fits.py`, which was written for IntuiCAM:
  `python write_fits.py assets/models/collar_shaft.step collar_shaft_fits_occt.step 20:h6 12:H7`.
- **Licence:** Open CASCADE is LGPL-2.1 with an exception; this file is its *output*
  for our input (MIT OR Apache-2.0). No Open CASCADE code is used by IntuiCAM.
- **Note:** Open CASCADE's writer puts `(enum value + 1)` into `limits_and_fits.grade`,
  two above the IT number (IT6 is written as `'8'`;
  `STEPCAFControl_GDTProperty::GetLimitsAndFits`, OCCT 7.8 and master), while its
  reader (`GetDimClassOfTolerance`) and NIST's STEP File Analyzer and Viewer
  (`sfa-dimtol.tcl`) take the grade as the IT number. The script passes the grade
  two below, so the file holds `'6'` and `'7'` as the CAx-IF practice means.
- **Cross-check (not in the repository):** an AP242 file written by Open CASCADE 7.8
  in a CERN-OHL-S project gives a Ø8 bore both `LIMITS_AND_FITS('H','hole','8','')`
  and explicit limits 0/+0.022 mm, which is H8 by ISO 286-2 Table 6: the grade is the
  IT number.
