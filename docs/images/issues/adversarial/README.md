# Adversarial test inputs

Generators and renders for issues filed from adversarial testing.

- `rev.py out.stl "z,r z,r ..." [segments]`: binary STL of a body of revolution from an
  outer `(z, r)` polyline (axis points added at the ends).
- `revloop.py out.stl "z,r z,r ..." [segments] [x_offset]`: binary STL of a revolved
  closed `(z, r)` loop (bores, cavities, grooves).
- `plot.py prog.ngc out.png "z,r ..." [title] [zmin,zmax] [rmin,rmax]`: half section of
  the part in setup coordinates and the programmed tool-tip path (rapids dashed red,
  feeds blue, arcs green; X read as a diameter).
