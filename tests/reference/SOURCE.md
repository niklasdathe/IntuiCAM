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
