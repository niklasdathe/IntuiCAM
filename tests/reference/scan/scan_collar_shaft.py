"""Simulated IntuiSCAN scan of IntuiCAM's collar shaft with known size errors.

Run from a checkout of niklasdathe/IntuiSCAN after `cargo build --release`:

    PYTHONPATH=. python3 scan_collar_shaft.py OUT.json

Everything is SIMULATED: no scanner has been built. The frames come from IntuiSCAN's
sensor and optics model (sim/e2e, parameters params/tls2.yaml); the edges, the
calibration and the profile come from its real runtime (`intuiscan` CLI), which never
sees the shape below.
"""
import multiprocessing as mp
import json
import shutil
import subprocess
import sys
from pathlib import Path

import numpy as np

from sim.e2e import campaign as K, params as P, scenes as S

# The drawing's outer contour (z, r) with IntuiCAM's default 0.2 x 45 degree edge break on
# its convex edges (intuicam_cam::samples::collar_shaft_section; the bore is not visible),
# cut with these diameter errors (mm):
FRONT = 0.012  # Ø20 in front of the collar, 12 µm over
GROOVE = -0.030  # Ø17 groove
COLLAR = 0.0  # Ø30
BACK = -0.007  # Ø20 behind the collar, 7 µm under
ECC = 0.004  # the part runs out: centre 4 µm off the spindle axis

VZ, RPM, DZ = 2.0, 600.0, 0.2  # one revolution per 0.2 mm bin
Z0, Z1 = -59.9, -0.1
CHUNK = 125
FRAMES = int((Z1 - Z0) / VZ * 125)
WORK = Path("/tmp/intuiscan-collar-shaft")  # rewritten on every run


# (z, r, error of the diameter there), back to front
CONTOUR = [
    (-60.0, 14.8, COLLAR), (-59.8, 15.0, COLLAR), (-30.2, 15.0, COLLAR), (-30.0, 14.8, COLLAR),
    (-30.0 + 1e-6, 10.0, BACK), (-24.2, 10.0, BACK), (-24.0, 9.8, BACK),
    (-24.0 + 1e-6, 8.5, GROOVE), (-21.0 - 1e-6, 8.5, GROOVE),
    (-21.0, 9.8, FRONT), (-20.8, 10.0, FRONT), (-1.0, 10.0, FRONT), (0.0, 9.0, FRONT),
]


class Shaft(S.Part):
    def D_at(self, z):
        zs = [c[0] for c in CONTOUR]
        return np.interp(np.asarray(z, float), zs, [2 * r + e for _, r, e in CONTOUR])


def build():
    return K.standard_build(P.load(), 1)


def machine():
    return K.cal_machine(seed=1, rpm=RPM, vz=VZ)


def pin(job):
    i, d = job
    rng = np.random.default_rng([405, i])
    part = S.Part("pin", D=d, id=f"pin{d:g}", surface="polished")
    shot = S.Shot(n=125, z0=-10.0, theta0=rng.uniform(0, 2 * np.pi), artifact_id=f"pin{d:g}")
    S.capture(build(), K.cal_machine(seed=1), part, shot, WORK / "cal" / f"pin{d:g}", rng)


def chunk(k):
    b, m = build(), machine()
    fr = b.frame_rate
    t0 = k * CHUNK / fr
    n = min(CHUNK, FRAMES - k * CHUNK)
    z0 = Z0 + VZ * t0
    part = Shaft("collar shaft", ecc_mm=ECC)
    # the image of this stretch (as sim/e2e/study_profile.py)
    dfc = float(np.asarray(b.rx.info(np.array([0.5 * float(part.D_at(z0))]), 0.0)
                           ["defocus_obj_mm"]).ravel()[0])
    table = S.table_sep(lambda z: 0.5 * part.D_at(z), (z0 - 0.3, z0 + VZ * n / fr + 0.3),
                        b.optics, defocus_mm=dfc)
    shot = S.Shot(n=n, z0=z0, theta0=2 * np.pi * RPM / 60 * t0, t0_s=t0)
    f, aux, _ = S.capture(b, m, part, shot, None,
                          np.random.default_rng([406, k]), table=table, write=False)
    for a in aux:
        a["frame"] += k * CHUNK
        a["t_us"] += round(t0 * 1e6)
    return f, aux


def cli(*args):
    subprocess.run(["target/release/intuiscan", *map(str, args)], check=True)


def main(out):
    shutil.rmtree(WORK, ignore_errors=True)
    b, m = build(), machine()
    assert b.frame_rate == 125
    S.write_dark_flat(b, WORK / "cal", np.random.default_rng(404), n=64)
    S.write_dark_flat(b, WORK, np.random.default_rng(404), n=64)
    with mp.get_context("fork").Pool(4) as pool:
        pool.map(pin, list(enumerate(K.CAL_D)), chunksize=1)
        arts = [dict(id=f"pin{d:g}", kind="pin", diameter_mm=d, u_diameter_um=K.U_CERT_UM,
                     center_x_mm=0.0, certificate="simulated") for d in K.CAL_D]
        (WORK / "cal" / "artifacts.json").write_text(json.dumps(
            {"format": "intuiscan-artifacts-v1", "artifacts": arts,
             "captures": {a["id"]: a["id"] for a in arts}}))
        K.calibrate(WORK / "cal")
        print("calibrated", flush=True)
        parts = pool.map(chunk, range(-(-FRAMES // CHUNK)), chunksize=1)
    meta = S.meta_dict(b, "measure", z_um_per_count=m.z_um_per_count,
                       theta_counts_per_rev=float(m.enc_cpr), dark_capture="../dark",
                       flat_capture="../flat")
    S.write_capture(WORK / "scan", np.concatenate([p[0] for p in parts]),
                    [a for p in parts for a in p[1]], meta)
    cal = WORK / "cal" / "calib.json"
    cli("replay", WORK / "scan", "--out", WORK / "edges.csv", "--method", "fit", "--calib", cal)
    cli("profile", WORK / "edges.csv", "--out", out, "--calib", cal, "--method", "fit",
        "--dz", DZ, "--guideway", "10/300")  # as straight as the simulated slide


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
