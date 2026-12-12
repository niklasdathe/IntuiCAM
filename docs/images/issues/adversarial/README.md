# Adversarial test inputs

Generators and renders for issues filed from adversarial testing.

- `rev.py out.stl "z,r z,r ..." [segments]`: binary STL of a body of revolution from an
  outer `(z, r)` polyline (axis points added at the ends).
- `revloop.py out.stl "z,r z,r ..." [segments] [x_offset]`: binary STL of a revolved
  closed `(z, r)` loop (bores, cavities, grooves).
- `plot.py prog.ngc out.png "z,r ..." [title] [zmin,zmax] [rmin,rmax]`: half section of
  the part in setup coordinates and the programmed tool-tip path (rapids dashed red,
  feeds blue, arcs green; X read as a diameter).
- `gen.py SEED out.stl`: a random turned part (steps, tapers, grooves, arcs, optional
  bore), deterministic per seed; prints the `(z, r)` loop in setup coordinates.
- `orient.py loopfile plan.json`: the loop in IntuiCAM's setup frame (flipped when the
  plan turned the part round), from the plan's `workpiece.section`.
- `oracle2.py prog.ngc "loop"`: independent nose-circle check of every G0/G1 against
  the part: tip to nose centre per LinuxCNC `interp_queue.cc` `latheorigin_x/z`.
- `fuzz.sh FROM TO [plan args]`: plans seeds, runs LinuxCNC's `rs274` and the oracle.
