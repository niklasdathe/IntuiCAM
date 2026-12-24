# Gaps of the neighbouring tools on the Intui lathe's turret

`neighbour_gaps.json`: for the cuts of IntuiLATHE's `mechanics/turret/reach.py` (commit 34a6a26) the
smallest distance between each tool beside the cutting one and the chuck (jaws as the ring they
sweep) or the work. Computed 2026-12-24 by IntuiLATHE's own code: SolidCraft solid models of the
standard tool set, placed by `turret.model`, distances by manifold3d (`Manifold.min_gap`). It is an
independent implementation in 3D; IntuiCAM computes the same gaps in the lathe half-plane.

Calculated, nothing is measured. Two cuts are not in `reach.py` and were added here: facing the
Ø100 disc to the centre before it is drilled, and boring it with the bar at 32 mm. IntuiLATHE's
`turret/README.md` names both as collisions. Since that commit the drill chuck is 28 mm wide (34 before) and
the chuck 74.5 mm deep with its jaws; the three outside threads 5 mm from the jaws are new.

Fields: `x` radius and `z` (from the jaw face) of the cutting corner in mm; `tool` and
`neighbour` are tool numbers; `longer` is how much further out than the library the cutting bar is
set; `outer_jaws`: jaws of radius 62 instead of 50; `work`: cylinders `[z0, z1, r, bore r]`;
`gap_mm`: 0 is contact or overlap. Gaps above 40 mm are left out.

Licence: IntuiLATHE and IntuiCAM have the same owner.
