"""Simulated IntuiSCAN scan of IntuiCAM's collar shaft with known length errors.

Run from a checkout of niklasdathe/IntuiSCAN after `cargo build --release`, with this folder
on the path:

    PYTHONPATH=.:THIS_FOLDER python3 scan_collar_shaft_faces.py OUT.json

Like `scan_collar_shaft.py`, but the scan starts and ends beside the part, so the profile also
has its two ends. The diameters are those of that script; the faces stand at:

    front 0, groove -21.05 and -24.05, collar -30.05 (all well inside ISO 2768-m),
    back -60.45 (the shaft is 0.45 mm too long, 0.15 mm outside ±0.3 mm).

Everything is SIMULATED: no scanner has been built.
"""
import sys
from pathlib import Path

import numpy as np

import scan_collar_shaft as base
from sim.e2e import scenes as S

GROOVE_FRONT, GROOVE_BACK, COLLAR, BACK = -21.05, -24.05, -30.05, -60.45
GONE = -20.0  # "diameter" beside the part: the edge is out of the field (study_faces.py)


def moved(z):
    """Where the point of the drawing at `z` lies on this shaft."""
    drawn = [-60.0, -59.8, -30.2, -30.0, -24.0, -21.0, -1.0, 0.0]
    made = [BACK, BACK + 0.2, COLLAR - 0.2, COLLAR, GROOVE_BACK, GROOVE_FRONT, -1.0, 0.0]
    return float(np.interp(z, drawn, made))


base.CONTOUR = [(moved(z), r, e) for z, r, e in base.CONTOUR]
base.Z0, base.Z1 = BACK - 0.8, 0.8
base.FRAMES = int((base.Z1 - base.Z0) / base.VZ * 125)
base.WORK = Path("/tmp/intuiscan-collar-shaft-faces")  # rewritten on every run

table_sep = S.table_sep


def with_ends(radius, *a, **k):
    """The separation table of a part that ends at its faces."""
    def ended(z):
        z = np.asarray(z, float)
        return np.where((z > 0.0) | (z < BACK), 0.5 * GONE, radius(z))
    return table_sep(ended, *a, **k)


S.table_sep = with_ends

if __name__ == "__main__":
    base.main(Path(sys.argv[1]).resolve())
