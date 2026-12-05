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
