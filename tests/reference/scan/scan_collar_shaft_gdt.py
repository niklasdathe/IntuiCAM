"""Simulated IntuiSCAN scan of the collar shaft with known form and location errors.

As `scan_collar_shaft.py`, and at ten places the carriage stops for `DWELL` frames: during
the sweep the lathe turns once per section with 12 frames, too few to see a section's form.

    PYTHONPATH=.:<this directory> python3 scan_collar_shaft_gdt.py OUT.json [STOPS.json]

With STOPS.json, from `intuicam scan-stops part.step --report STOPS.json`, the carriage
stops where IntuiCAM planned it, at its spindle speed and for its number of frames.

Everything is SIMULATED. The errors below go into the frames only; the runtime that makes
the profile never sees them.
"""
import json
import multiprocessing as mp
import shutil
import sys
from pathlib import Path

import numpy as np

import scan_collar_shaft as C
from sim.e2e import campaign as K, scenes as S

# Centre of each stretch in the plane across the axis (mm), as the chuck holds the part.
# Ø30 lies 4 µm off the spindle axis; Ø20 in front of the collar is 5 µm off Ø30's axis, at
# right angles to that; Ø20 behind the collar is coaxial with Ø30.
CENTRE_30 = np.array([0.004, 0.0])
CENTRE_FRONT = CENTRE_30 + np.array([0.0, 0.005])
# Ø20 in front of the collar has three lobes of this amplitude (mm): a roundness deviation
# of 4 µm.
LOBES, LOBE = 3, 0.002

DWELLS = [-3.0, -11.0, -19.0, -22.5, -25.5, -28.5, -33.0, -41.0, -49.0, -57.0]
DWELL = 160
# 12 turns in 149 frames: every frame of a dwell sees another angle
RPM = 7500 * 12 / 149


class Held(S.Machine):
    """The machine with this part in its chuck: where the part's outline is, seen at the
    angle theta, relative to a round part on the spindle axis."""

    def Xc(self, z, t, theta, rng=None):
        front = z > -21.0
        cx, cy = CENTRE_FRONT if front else CENTRE_30
        off = cx * np.cos(theta) + cy * np.sin(theta)
        # outline of r = R + a cos(n psi): its support function, to a^2 n^2 / 2R < 1e-5 mm
        off += LOBE * np.cos(LOBES * theta) if front else 0.0
        return super().Xc(z, t, theta, rng) + off


def machine(vz):
    m = C.machine()
    held = Held(**{k: getattr(m, k) for k in m.__dataclass_fields__})
    held.rpm, held.vz = RPM, vz
    return held


def stretch(job):
    """Frames `first..first + n` from z0 on; a dwell when `vz` is 0."""
    first, n, z0, vz = job
    b = C.build()
    fr = b.frame_rate
    t0 = first / fr
    part = C.Shaft("collar shaft")
    dfc = float(np.asarray(b.rx.info(np.array([0.5 * float(part.D_at(z0))]), 0.0)
                           ["defocus_obj_mm"]).ravel()[0])
    table = S.table_sep(lambda z: 0.5 * part.D_at(z), (z0 - 0.3, z0 + vz * n / fr + 0.3),
                        b.optics, defocus_mm=dfc)
    shot = S.Shot(n=n, z0=z0, theta0=2 * np.pi * RPM / 60 * t0, t0_s=t0)
    f, aux, _ = S.capture(b, machine(vz), part, shot, None,
                          np.random.default_rng([407, first]), table=table, write=False)
    for a in aux:
        a["frame"] += first
        a["t_us"] += round(t0 * 1e6)
    return f, aux


def jobs():
    out = []
    for k in range(-(-C.FRAMES // C.CHUNK)):
        first = k * C.CHUNK
        out.append((first, min(C.CHUNK, C.FRAMES - first), C.Z0 + C.VZ * first / 125, C.VZ))
    first = C.FRAMES
    for z in DWELLS:
        out.append((first, DWELL, z, 0.0))
        first += DWELL
    return out


def main(out):
    work = C.WORK
    shutil.rmtree(work, ignore_errors=True)
    b = C.build()
    S.write_dark_flat(b, work / "cal", np.random.default_rng(404), n=64)
    S.write_dark_flat(b, work, np.random.default_rng(404), n=64)
    with mp.get_context("fork").Pool(4) as pool:
        pool.map(C.pin, list(enumerate(K.CAL_D)), chunksize=1)
        arts = [dict(id=f"pin{d:g}", kind="pin", diameter_mm=d, u_diameter_um=K.U_CERT_UM,
                     center_x_mm=0.0, certificate="simulated") for d in K.CAL_D]
        (work / "cal" / "artifacts.json").write_text(json.dumps(
            {"format": "intuiscan-artifacts-v1", "artifacts": arts,
             "captures": {a["id"]: a["id"] for a in arts}}))
        K.calibrate(work / "cal")
        print("calibrated", flush=True)
        parts = pool.map(stretch, jobs(), chunksize=1)
    m = machine(0.0)
    meta = S.meta_dict(b, "measure", z_um_per_count=m.z_um_per_count,
                       theta_counts_per_rev=float(m.enc_cpr), dark_capture="../dark",
                       flat_capture="../flat")
    S.write_capture(work / "scan", np.concatenate([p[0] for p in parts]),
                    [a for p in parts for a in p[1]], meta)
    cal = work / "cal" / "calib.json"
    C.cli("replay", work / "scan", "--out", work / "edges.csv", "--method", "fit",
          "--calib", cal)
    C.cli("profile", work / "edges.csv", "--out", out, "--calib", cal, "--method", "fit",
          "--dz", C.DZ)


if __name__ == "__main__":
    if len(sys.argv) > 2:  # before the pools fork
        plan = json.loads(Path(sys.argv[2]).read_text())
        DWELLS = [s["z"] for s in plan["stops"]]
        DWELL, RPM = plan["frames"], plan["rpm"]
    main(Path(sys.argv[1]).resolve())
