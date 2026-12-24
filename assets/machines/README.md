# Outlines of the machine beside the work

`intui-lathe-clearance.json`: what rides on the X slide of the Intui lathe and can come within
50 mm of the spindle axis (turret disc, housing, foot, cover, coolant tube, sheet over the
slide), as outlines seen along Z, in slabs of 3 mm or more. Holes are filled and the outlines are
drawn to 0.1 mm. Frame and fields: `intuicam_tooling::SlidePart`.

Source: the list `clearance` of the `manifest.json` that IntuiLATHE's
`python3 -m design.sim_model` writes (same owner). Calculated from the CAD, nothing is measured.
After a new export copy the list here; a test compares the two.
