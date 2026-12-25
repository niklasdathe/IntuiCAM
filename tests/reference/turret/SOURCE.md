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

The rows of the job "parts of set 0.3.0" are the parts that set 0.3.0 adds (IntuiLATHE commit 3ff039c,
2026-12-24): each at the deepest cut `swap_cut` of `reach.py` gives it, on a bar 15 and 35 mm out of the
jaws, with the gap of every tool beside it worked out separately in the same way. Cuts that end behind the
jaw face are left out.
The rows of "parts of set 0.3.1" are the small centre drill, computed the same way on 2026-12-25 (IntuiLATHE issue 189).

Fields: `x` radius and `z` (from the jaw face) of the cutting corner in mm; `tool` and
`neighbour` are tool numbers; `longer` is how much further out than the library the cutting bar is
set; `outer_jaws`: jaws of radius 62 instead of 50; `work`: cylinders `[z0, z1, r, bore r]`;
`gap_mm`: 0 is contact or overlap. Gaps above 40 mm are left out.

`slide_gaps.json`: smallest distance (mm) between a part of the X slide and a round bar, on the
meshes that IntuiLATHE's `design/sim_model.py` writes, by manifold3d 4.0.0 (`Manifold.min_gap`),
2026-12-25 (IntuiLATHE commit 78ffdc5: lugs with a hollow for the quill, shorter sheet). The bar has the radius `bar_r` and reaches `behind` mm past the tool plane, away from
the chuck; `station` (disc turned back by 45° per station) stands at the work with the tool tip at
`tip_x`. Gaps above 40 mm are left out, and parts more than 50 mm from the spindle axis, which no
work reaches. A second point, by bisection on the intersection of the same meshes: with station 3 and
a Ø50 bar reaching 30 mm past the tool plane, disc and bar first touch with the tip at X 10.951.

Licence: IntuiLATHE and IntuiCAM have the same owner.
